//! The whole program against a stand-in for the database that writes down what it is asked.
use std::{
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Router,
    body::{Body, Bytes},
    extract::State,
    http::{HeaderMap, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
};
use futures_util::{StreamExt, stream};
use reqwest::{Client, header};
use ryvista::config::{Args, parse};
use serde_json::{Value, json};
use tokio::{net::TcpListener, sync::mpsc};

#[derive(Clone, Default)]
struct Database {
    /// Whether it has users: then `reader` with the password `secret` may read.
    users: bool,
    asked: Arc<Mutex<Vec<(String, String)>>>,
    /// Told when a slow search was given up.
    given_up: Option<mpsc::UnboundedSender<()>>,
    /// What was written, by its name.
    kept: Arc<Mutex<std::collections::BTreeMap<String, Value>>>,
    /// So many requests to write, or messages, are refused.
    busy: Arc<Mutex<u32>>,
    /// How many documents are found in `counted`.
    count: Arc<Mutex<u32>>,
    /// A request that is longer is refused, as by a proxy. 0: none is.
    most: Arc<Mutex<usize>>,
    /// Nobody hears whether a password is right.
    hangs: bool,
    /// The index is closed: no document is taken, whatever is in it.
    shut: Arc<Mutex<bool>>,
}

/// Takes documents as a database does: none twice, no number that is a word, and sometimes nothing at all.
fn bulk(db: &Database, body: &str) -> Response {
    let mut busy = db.busy.lock().unwrap();
    let lines: Vec<Value> = body.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let items: Vec<Value> = lines
        .chunks(2)
        .enumerate()
        .map(|(i, pair)| {
            let id = pair[0]["create"]["_id"].as_str().unwrap().to_string();
            let mut kept = db.kept.lock().unwrap();
            let there = kept.contains_key(&id);
            let (status, kind, why) = if *db.shut.lock().unwrap() {
                (400, "index_closed_exception", "closed")
            } else if *busy > 0 && i > 0 {
                (429, "es_rejected_execution_exception", "too much to do")
            } else if there {
                (409, "version_conflict_engine_exception", "it is there already")
            } else if pair[1]["n"].is_string() {
                (400, "document_parsing_exception", "n is no number")
            } else {
                kept.insert(id, pair[1].clone());
                return json!({"create": {"status": 201}});
            };
            json!({"create": {"status": status, "error": {"type": kind, "reason": why}}})
        })
        .collect();
    *busy = busy.saturating_sub(1);
    let errors = items.iter().any(|i| i["create"]["status"] != 201);
    axum::Json(json!({"errors": errors, "items": items})).into_response()
}

/// Removes the folder of a program that still runs, and may be writing into it.
fn remove(folder: &std::path::Path) {
    let start = std::time::Instant::now();
    while let Err(e) = std::fs::remove_dir_all(folder) {
        // (Windows removes no file that is open, and the program keeps one open for as long as it runs: that one stays)
        let open = cfg!(windows) && e.raw_os_error() == Some(32);
        if open && start.elapsed() > Duration::from_secs(1) {
            return;
        }
        assert!(open || e.kind() == std::io::ErrorKind::DirectoryNotEmpty, "{e}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

const READER: &str = "Basic cmVhZGVyOnNlY3JldA==";

async fn database(State(db): State<Database>, m: Method, uri: Uri, headers: HeaderMap, body: Bytes) -> Response {
    let (path, body) = (uri.path().to_string(), String::from_utf8_lossy(&body).to_string());
    db.asked.lock().unwrap().push((format!("{m} {path}"), body.clone()));
    if db.users && headers.get("authorization").is_none_or(|a| a != READER) {
        return (
            StatusCode::UNAUTHORIZED,
            axum::Json(json!({"error": {"reason": "who are you"}})),
        )
            .into_response();
    }
    match path.as_str() {
        "/" => axum::Json(json!({"version": {"number": "9.9.9"}})).into_response(),
        "/_security/_authenticate" if db.hangs => std::future::pending().await,
        "/_security/_authenticate" if !db.users => StatusCode::BAD_REQUEST.into_response(),
        "/moved/_field_caps" => (StatusCode::FOUND, [("location", "http://127.0.0.1:1/")]).into_response(),
        "/long/_search" => {
            let piece = Bytes::from(vec![b' '; 1 << 20]);
            Body::from_stream(stream::iter(0..100).map(move |_| Ok::<_, std::io::Error>(piece.clone()))).into_response()
        }
        "/slow/_search" => {
            struct Told(mpsc::UnboundedSender<()>);
            impl Drop for Told {
                fn drop(&mut self) {
                    let _ = self.0.send(());
                }
            }
            let _told = Told(db.given_up.clone().unwrap());
            tokio::time::sleep(Duration::from_secs(60)).await;
            StatusCode::OK.into_response()
        }
        "/filled/_bulk" => axum::Json(json!({"errors": true, "items": [
            {"create": {}},
            {"create": {"error": {"reason": "[1:7] failed to parse field [n]", "caused_by": {"reason": "no number"}}}},
        ]}))
        .into_response(),
        "/closed/_bulk" | "/broken/_bulk" => {
            axum::Json(json!({"errors": false, "items": [{"create": {}}]})).into_response()
        }
        "/closed/_refresh" => StatusCode::FORBIDDEN.into_response(),
        "/broken/_refresh" => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        p if p.ends_with("/_bulk") && (1..body.len()).contains(&*db.most.lock().unwrap()) => {
            StatusCode::PAYLOAD_TOO_LARGE.into_response()
        }
        p if p.ends_with("/_bulk") => bulk(&db, &body),
        "/there/_mapping" if m == Method::GET => {
            let known = json!({"properties": {"follow": {"type": "text"}}});
            axum::Json(json!({"there": {"mappings": {"properties": {"ryvista": known}}}})).into_response()
        }
        p if p.ends_with("/_count") => axum::Json(json!({"count": 7})).into_response(),
        p if m == Method::GET && p.ends_with("/_mapping") => StatusCode::NOT_FOUND.into_response(),
        "/counted/_search" => {
            axum::Json(json!({"hits": {"total": {"value": *db.count.lock().unwrap()}}})).into_response()
        }
        "/silent/_search" => std::future::pending().await,
        "/_search" if body.contains("refused") => StatusCode::BAD_REQUEST.into_response(),
        "/_snapshot/r/s" => axum::Json(json!({"snapshots": [{"indices": ["a", "b"]}]})).into_response(),
        "/_cat/indices/r-*" => axum::Json(json!([{"index": "r-b"}])).into_response(),
        "/old/_delete_by_query" => StatusCode::SERVICE_UNAVAILABLE.into_response(),
        "/nothing-*/_field_caps" => axum::Json(json!({"indices": [], "fields": {}})).into_response(),
        "/counted/_field_caps" => axum::Json(json!({"indices": ["counted"], "fields": {"t": {}}})).into_response(),
        "/late" if *db.busy.lock().unwrap() > 0 => {
            *db.busy.lock().unwrap() -= 1;
            StatusCode::SERVICE_UNAVAILABLE.into_response()
        }
        "/ringing/_search" => axum::Json(json!({"hits": {"total": {"value": 132}}})).into_response(),
        p if p.ends_with("/_pit") && m == Method::POST => axum::Json(json!({"id": "pit-1"})).into_response(),
        _ => axum::Json(json!({"hits": {"hits": []}})).into_response(),
    }
}

async fn start(db: &Database, args: &[&str]) -> Result<(String, Client), String> {
    let upstream = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let to = format!("db=http://{}", upstream.local_addr().unwrap());
    let router = Router::new().fallback(database).with_state(db.clone());
    tokio::spawn(async move { axum::serve(upstream, router).await });
    let args = args.iter().map(|s| s.to_string()).chain([to]);
    let Args::Run(config) = parse(args)? else {
        unreachable!()
    };
    let app = Arc::new(ryvista::app(&config)?);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address: SocketAddr = listener.local_addr().unwrap();
    tokio::spawn(ryvista::serve(listener, app, std::future::pending()));
    Ok((
        format!("http://{address}"),
        Client::builder().no_proxy().build().unwrap(),
    ))
}

async fn ask(c: &Client, url: &str, cookie: &str, body: Value) -> (StatusCode, Value) {
    let r = c
        .post(url)
        .header("x-ryvista", "1")
        .header("cookie", cookie)
        .json(&body)
        .send()
        .await
        .unwrap();
    (r.status(), r.json().await.unwrap_or_default())
}

#[tokio::test]
async fn only_reading_requests_reach_the_database() {
    let db = Database::default();
    let (url, c) = start(&db, &[]).await.unwrap();
    let scope = json!({"index": "logs-*", "time": {"field": "t", "from": 0, "to": 1000}});
    let api = format!("{url}/api/db/db");
    for (path, body) in [
        ("fields", json!({"index": "logs-*"})),
        ("search", json!({"scope": scope})),
        ("drawn", json!({"scope": scope, "field": "message", "size": 1000})),
        (
            "computed",
            json!({"scope": scope, "computed": {"name": "x", "formula": "ms / 2", "from": [["ms", "number"]]}}),
        ),
        (
            "chart",
            json!({"scope": scope, "metric": {"op": "formula", "field": "count(level: error) / count()"}}),
        ),
        ("search", json!({"scope": scope, "cursor": {"pit": "x", "after": [1]}})),
        (
            "histogram",
            json!({"scope": scope, "interval_ms": 100, "time_zone": "UTC"}),
        ),
        ("values", json!({"scope": scope, "field": "host"})),
        (
            "chart",
            json!({"scope": scope, "metric": {"op": "avg", "field": "ms"}, "split": {"field": "host", "size": 5}}),
        ),
        (
            "console",
            json!({"method": "POST", "path": "/logs/_count", "body": {"query": {"match_all": {}}}}),
        ),
        (
            "spread",
            json!({"scope": scope, "field": "ms", "from": 0, "to": 10, "interval": 1}),
        ),
        (
            "places",
            json!({"scope": scope, "field": "at", "metric": {"op": "count"},
                   "part": {"top": 1, "left": 0, "bottom": 0, "right": 1, "zoom": 3}}),
        ),
        ("esql", json!({"query": "FROM logs | LIMIT 1"})),
        ("ids", scope.clone()),
        ("docs", json!({"index": "logs-*", "docs": [{"index": "a", "id": "1"}]})),
        ("close", json!({"pit": "x"})),
    ] {
        let (status, body) = ask(&c, &format!("{api}/{path}"), "", body).await;
        assert_eq!(status, 200, "{path}: {body}");
    }
    c.get(format!("{api}/indices")).send().await.unwrap();
    c.get(format!("{api}/info")).send().await.unwrap();
    for part in ["health", "indices", "nodes", "settings"] {
        c.get(format!("{api}/overview/{part}")).send().await.unwrap();
    }
    for (method, path) in [
        ("DELETE", "logs"),
        ("POST", "_bulk"),
        ("GET", "logs/_flush"),
        ("GET", "a/../_flush"),
    ] {
        let (status, _) = ask(
            &c,
            &format!("{api}/console"),
            "",
            json!({"method": method, "path": path}),
        )
        .await;
        assert_eq!(status, 400, "{method} {path}");
    }
    let mut asked: Vec<String> = db.asked.lock().unwrap().iter().map(|a| a.0.clone()).collect();
    asked.sort();
    asked.dedup();
    let reading = [
        "DELETE /_pit",
        "GET /",
        "GET /_cat/indices",
        "GET /_cat/nodes",
        "GET /_cluster/health",
        "GET /_resolve/index/*",
        "GET /logs-*/_field_caps",
        "POST /_query",
        "POST /_search",
        "POST /logs-*/_pit",
        "POST /logs-*/_search",
        "POST /logs/_count",
    ];
    assert_eq!(asked, reading);
    // and there is no other way in
    for (method, path) in [
        (Method::DELETE, "/api/db/db/logs"),
        (Method::PUT, "/api/db/db/search"),
        (Method::POST, "/api/db/db/_bulk"),
        (Method::POST, "/_bulk"),
        (Method::GET, "/api/db/other/indices"),
    ] {
        let r = c
            .request(method, format!("{url}{path}"))
            .header("x-ryvista", "1")
            .send()
            .await
            .unwrap();
        assert!(r.status().is_client_error(), "{path}");
    }
}

#[tokio::test]
async fn the_console_shows_errors_and_can_be_left_out() {
    let db = Database::default();
    let (url, c) = start(&db, &[]).await.unwrap();
    let send = |url: String| {
        let r = c.post(format!("{url}/api/db/db/console")).header("x-ryvista", "1");
        r.json(&json!({"method": "GET", "path": "moved/_field_caps"})).send()
    };
    let r = send(url).await.unwrap();
    assert_eq!(
        (r.status().as_u16(), r.headers()["x-status"].to_str().unwrap()),
        (200, "302")
    );
    let (url, _) = start(&db, &["--no-console"]).await.unwrap();
    assert_eq!(send(url).await.unwrap().status(), 403);
}

#[tokio::test]
async fn index_names_do_not_lead_elsewhere() {
    let db = Database::default();
    let (url, c) = start(&db, &[]).await.unwrap();
    let fields = format!("{url}/api/db/db/fields");
    for index in ["_all", "", "a,_cluster", ".."] {
        let (status, said) = ask(&c, &fields, "", json!({"index": index})).await;
        assert!(status == 400 && said["error"].is_string(), "{index}: {status} {said}");
        assert!(db.asked.lock().unwrap().is_empty(), "{index}");
    }
    assert_eq!(ask(&c, &fields, "", json!({"index": "../_cluster"})).await.0, 200);
    let asked = db.asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].0, "GET /..%2F_cluster/_field_caps");
}

#[tokio::test]
async fn every_error_says_what_is_wrong() {
    let (url, c) = start(&Database::default(), &[]).await.unwrap();
    for (path, status) in [
        ("api/login", 405),
        ("foo", 404),
        ("api/foo", 404),
        ("api/db/%ff/info", 400),
        ("api/db/none/info", 404),
    ] {
        let r = c.get(format!("{url}/{path}")).send().await.unwrap();
        assert_eq!(
            (r.status().as_u16(), &r.headers()["content-type"]),
            (status, &"application/json".parse().unwrap())
        );
        let said: Value = r.json().await.unwrap();
        assert!(said["error"].as_str().is_some_and(|e| e.len() > 5), "{path}: {said}");
    }
}

#[tokio::test]
async fn a_search_that_fails_leaves_nothing_open() {
    let db = Database::default();
    let (url, c) = start(&db, &[]).await.unwrap();
    let search = async |scope: Value| {
        db.asked.lock().unwrap().clear();
        let body = json!({"scope": scope, "size": 1});
        let (status, _) = ask(&c, &format!("{url}/api/db/db/search"), "", body).await;
        for _ in 0..40 {
            if db.asked.lock().unwrap().iter().any(|a| a.0 == "DELETE /_pit") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let asked: Vec<String> = db.asked.lock().unwrap().iter().map(|a| a.0.clone()).collect();
        (status.as_u16(), asked)
    };
    let wrong = json!({"name": "x", "formula": "nothing(", "from": []});
    // (what this program sees itself does not reach the database)
    assert_eq!(search(json!({"index": "a", "computed": [wrong]})).await, (400, vec![]));
    let (open, close) = ("POST /a/_pit", "DELETE /_pit");
    assert_eq!(
        search(json!({"index": "a", "query": "refused"})).await,
        (400, [open, "POST /_search", close].map(String::from).to_vec())
    );
    let good = search(json!({"index": "a", "query": "x"})).await;
    assert_eq!(good, (200, [open, "POST /_search"].map(String::from).to_vec()));
}

#[tokio::test]
async fn a_restore_looks_only_at_what_is_restored() {
    let db = Database::default();
    let (url, c) = start(&db, &["--manage"]).await.unwrap();
    let restore = async |indices: &str| {
        let what = json!({"do": "restore", "repository": "r", "snapshot": "s", "indices": indices, "before": "r-"});
        ask(&c, &format!("{url}/api/db/db/manage"), "", what).await
    };
    assert_eq!(restore("a").await.0, StatusCode::OK);
    for both in ["b", "*", "a,b"] {
        let (status, said) = restore(both).await;
        assert!(
            status == 409 && said["error"].as_str().unwrap().contains("r-b"),
            "{said}"
        );
    }
}

#[tokio::test]
async fn other_pages_in_the_browser_are_refused() {
    let (url, c) = start(&Database::default(), &[]).await.unwrap();
    let body = json!({"index": "a"});
    let plain = c
        .post(format!("{url}/api/db/db/fields"))
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(plain.status(), 403);
    for (host, status) in [
        ("evil.example:5602", 403),
        ("localhost:5602", 200),
        ("127.0.0.1", 200),
        ("[::1]:80", 200),
    ] {
        let r = c
            .get(format!("{url}/"))
            .header(header::HOST, host)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), status, "{host}");
        assert!(
            status == 403
                || r.headers()["content-security-policy"]
                    .to_str()
                    .unwrap()
                    .contains("default-src 'none'")
        );
    }
    let (url, c) = start(&Database::default(), &["--url", "https://logs.example.com"])
        .await
        .unwrap();
    let r = c
        .get(format!("{url}/"))
        .header(header::HOST, "logs.example.com")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
}

/// A proxy on the same computer brings people of other computers, whether Ryvista was told about it or not.
#[tokio::test]
async fn behind_a_proxy_nobody_is_at_this_computer() {
    let db = Database::default();
    let (url, c) = start(&db, &["--manage", "--url", "https://logs.example.com"])
        .await
        .unwrap();
    let delete = json!({"do": "delete_index", "index": "a"});
    let post = async |url: &str, path: &str, name: &str, value: &str, body: &Value| {
        let r = c.post(format!("{url}/api/db/db/{path}")).header("x-ryvista", "1");
        r.header(name, value).json(body).send().await.unwrap().status()
    };
    for host in ["logs.example.com", "localhost"] {
        assert_eq!(post(&url, "manage", "host", host, &delete).await, 401, "{host}");
        assert_eq!(post(&url, "fields", "host", host, &json!({"index": "a"})).await, 401);
    }
    let r = c.get(format!("{url}/api/db/db/info")).send().await.unwrap();
    assert!(r.status() == 403 && r.text().await.unwrap().contains("--open-to-all"));
    // everyone may read, and nobody changes anything
    let args = ["--manage", "--open-to-all", "--url", "https://logs.example.com"];
    let (open, _) = start(&db, &args).await.unwrap();
    assert_eq!(post(&open, "fields", "x-a", "b", &json!({"index": "a"})).await, 200);
    assert_eq!(post(&open, "manage", "x-a", "b", &delete).await, 403);
    // (another site whose name leads here, and the names that no site can have)
    for (host, status) in [
        ("evil.example", 403),
        ("ryvista:5602", 200),
        ("10.0.0.7:5602", 200),
        ("[fe80::1]", 200),
    ] {
        assert_eq!(
            post(&open, "fields", "host", host, &json!({"index": "a"})).await,
            status,
            "{host}"
        );
    }
    // without --url
    let (url, _) = start(&db, &["--manage"]).await.unwrap();
    let port = url.rsplit_once(':').unwrap().1;
    for (name, value) in [
        ("x-forwarded-for", "1.2.3.4"),
        ("forwarded", "for=1.2.3.4"),
        ("via", "1.1 proxy"),
        ("x-real-ip", "1.2.3.4"),
        ("origin", "https://logs.example.com"),
        ("origin", "null"),
    ] {
        assert_eq!(post(&url, "manage", name, value, &delete).await, 403, "{name}");
    }
    let old = tokio::task::spawn_blocking({
        let (port, body) = (port.to_string(), delete.to_string());
        move || {
            use std::io::{Read, Write};
            let mut s = std::net::TcpStream::connect(format!("127.0.0.1:{port}")).unwrap();
            let head =
                "POST /api/db/db/manage HTTP/1.0\r\nhost: localhost\r\nx-ryvista: 1\r\ncontent-type: application/json";
            write!(s, "{head}\r\ncontent-length: {}\r\n\r\n{body}", body.len()).unwrap();
            let mut answer = String::new();
            s.read_to_string(&mut answer).unwrap();
            answer
        }
    });
    assert!(old.await.unwrap().contains(" 403 "));
    assert!(!db.asked.lock().unwrap().iter().any(|(p, _)| p == "DELETE /a"));
    for origin in [
        format!("http://127.0.0.1:{port}"),
        "http://localhost:5602".into(),
        "http://[::1]:1".into(),
    ] {
        assert_eq!(
            post(&url, "fields", "origin", &origin, &json!({"index": "a"})).await,
            200,
            "{origin}"
        );
    }
    assert_eq!(post(&url, "manage", "x-a", "b", &delete).await, 200);
}

/// Every address that takes something is found in the source, so that a new one is tried too.
#[tokio::test]
async fn nothing_is_read_from_those_who_may_not_ask() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let source = include_str!("../src/server.rs");
    let posts: Vec<String> = source
        .split(".route(\"")
        .skip(1)
        .filter(|r| r.split(".route").next().unwrap().contains("post("))
        .map(|r| {
            r.split('"')
                .next()
                .unwrap()
                .replace("{db}", "db")
                .replace("{name}", "x")
        })
        .collect();
    assert!(posts.len() > 28, "{posts:?}");
    let db = Database {
        users: true,
        ..Default::default()
    };
    let (url, c) = start(&db, &["--manage", "--url", "https://logs.example.com"])
        .await
        .unwrap();
    let address = url.strip_prefix("http://").unwrap();
    let with = json!({"db": "db", "user": "reader", "password": "secret", "more": "x".repeat(20_000)});
    for path in posts {
        if matches!(path.as_str(), "/login" | "/logout") {
            let (status, _) = ask(&c, &format!("{url}/api{path}"), "", with.clone()).await;
            assert_eq!(status, 413, "{path}");
            continue;
        }
        // the answer comes before anything of the body was sent
        let mut s = tokio::net::TcpStream::connect(address).await.unwrap();
        let head =
            format!("POST /api{path} HTTP/1.1\r\nhost: localhost\r\nx-ryvista: 1\r\ncontent-type: application/json");
        s.write_all(format!("{head}\r\ncontent-length: 400000\r\n\r\n").as_bytes())
            .await
            .unwrap();
        let mut start = [0; 12];
        tokio::time::timeout(Duration::from_secs(5), s.read_exact(&mut start))
            .await
            .unwrap_or_else(|_| panic!("{path} waits for the body"))
            .unwrap();
        let status = String::from_utf8_lossy(&start).to_string();
        // (the database is the one that says who may read here: nobody has signed in, and it is asked nothing)
        assert!(status.ends_with("401") || status.ends_with("404"), "{path}: {status}");
    }
    assert!(db.asked.lock().unwrap().is_empty());
}

#[tokio::test]
async fn what_is_too_much_does_not_reach_the_database() {
    let db = Database::default();
    let (url, c) = start(&db, &["--manage"]).await.unwrap();
    let filter = json!({"op": "is", "field": "a", "value": 1});
    let scope = |more: Value| {
        let mut all = json!({"index": "a"});
        all.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        ("values", json!({"scope": all, "field": "a"}))
    };
    for (path, body) in [
        scope(json!({"query": "a ".repeat(6_000)})),
        scope(json!({"query": "a* ".repeat(101)})),
        scope(json!({"filters": vec![filter.clone(); 1_001]})),
        scope(json!({"filters": [{"op": "one_of", "field": "a", "values": vec![1; 1_001]}]})),
        scope(json!({"filters": [{"op": "is", "field": "a", "value": {"a": 1}}]})),
        scope(json!({"filters": [{"op": "like", "field": "a", "pattern": "x".repeat(10_001), "words": false}]})),
        (
            "esql",
            json!({"query": format!("FROM a | EVAL b = {}1", "1 + ".repeat(3_000))}),
        ),
        (
            "console",
            json!({"method": "POST", "path": "a/_search", "body": vec![json!({}); 20_001]}),
        ),
    ] {
        let (status, answer) = ask(&c, &format!("{url}/api/db/db/{path}"), "", body).await;
        let text = answer["error"].as_str().unwrap_or_default();
        assert!(
            status.is_client_error() && !text.is_empty() && !text.contains("column"),
            "{status} {text}"
        );
    }
    assert!(db.asked.lock().unwrap().is_empty());
    // any number of stars beside each other is one
    let (path, body) = scope(json!({"query": format!("a and {}", "*".repeat(20_000)), "filters": vec![filter; 1_000]}));
    assert_eq!(ask(&c, &format!("{url}/api/db/db/{path}"), "", body).await.0, 200);
    let asked = db.asked.lock().unwrap()[0].1.clone();
    assert!(asked.contains("\"*\"") && !asked.contains("**"));
}

/// A database that does not answer stops neither another one nor the alerts, and one account not the others.
#[tokio::test]
async fn nobody_takes_all_the_turns() {
    let (given_up, _told) = mpsc::unbounded_channel();
    let db = Database {
        given_up: Some(given_up),
        ..Default::default()
    };
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let other = format!("other=http://{}", l.local_addr().unwrap());
    let router = Router::new().fallback(database).with_state(Database::default());
    tokio::spawn(async move { axum::serve(l, router).await });
    let (url, c) = start(&db, &[&other]).await.unwrap();
    let slow = || {
        let r = c.post(format!("{url}/api/db/db/values")).header("x-ryvista", "1");
        tokio::spawn(r.json(&json!({"scope": {"index": "slow"}, "field": "a"})).send())
    };
    let all: Vec<_> = (0..80).map(|_| slow()).collect();
    let asked = || db.asked.lock().unwrap().iter().filter(|a| a.0.contains("slow")).count();
    for _ in 0..200 {
        if asked() == 64 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(asked(), 64);
    let address = format!("{url}/api/db/other/fields");
    let fields = ask(&c, &address, "", json!({"index": "a"}));
    let (status, _) = tokio::time::timeout(Duration::from_secs(5), fields).await.unwrap();
    assert_eq!(status, 200);
    all.iter().for_each(|t| t.abort());
}

#[tokio::test]
async fn signing_in_and_out() {
    let db = Database {
        users: true,
        ..Default::default()
    };
    let (url, c) = start(&db, &["--url", "https://logs.example.com"]).await.unwrap();
    let info = async |cookie: &str| -> Value {
        c.get(format!("{url}/api/db/db/info"))
            .header("cookie", cookie)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap()
    };
    assert_eq!(info("").await["state"], "sign_in");
    let fields = format!("{url}/api/db/db/fields");
    assert_eq!(ask(&c, &fields, "", json!({"index": "a"})).await.0, 401);

    let login = format!("{url}/api/login");
    let (status, _) = ask(
        &c,
        &login,
        "",
        json!({"db": "db", "user": "reader", "password": "wrong"}),
    )
    .await;
    assert_eq!(status, 403);
    let right = json!({"db": "db", "user": "reader", "password": "secret"});
    let r = c
        .post(&login)
        .header("x-ryvista", "1")
        .header("cookie", "__Host-ryvista-443=planted")
        .json(&right)
        .send()
        .await
        .unwrap();
    let set = r.headers()["set-cookie"].to_str().unwrap().to_string();
    for part in ["HttpOnly", "SameSite=Strict", "Secure"] {
        assert!(set.contains(part), "{set}");
    }
    let cookie = set.split(';').next().unwrap();
    // (the session ends when nobody uses it, and not twelve hours after the sign-in; and beside it another Ryvista may run,
    // which listens on the same port in a container of its own)
    assert!(
        !set.contains("Max-Age") && cookie.starts_with("__Host-ryvista-443="),
        "{set}"
    );
    assert!(
        cookie.len() > 60 && !set.contains("planted") && !set.contains("secret"),
        "{set}"
    );
    assert_eq!(info(cookie).await["state"], "ready");
    assert_eq!(ask(&c, &fields, cookie, json!({"index": "a"})).await.0, 200);
    assert_eq!(ask(&c, &fields, "ryvista=planted", json!({"index": "a"})).await.0, 401);

    ask(&c, &format!("{url}/api/logout"), cookie, json!({"db": "db"})).await;
    assert_eq!(ask(&c, &fields, cookie, json!({"index": "a"})).await.0, 401);
}

/// Who has not signed in hears nothing about the servers behind this one.
#[tokio::test]
async fn servers_are_not_named_to_everyone() {
    let through = ["--ssh", "geheim@inner.invalid", "--url", "https://logs.example.com"];
    let (url, c) = start(&Database::default(), &through).await.unwrap();
    let r = c.get(format!("{url}/api/db/db/info")).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::BAD_GATEWAY);
    let info = r.text().await.unwrap();
    let sign_in = json!({"db": "db", "user": "a", "password": "b"});
    let (_, login) = ask(&c, &format!("{url}/api/login"), "", sign_in).await;
    for text in [info, login.to_string()] {
        assert!(
            text.contains("db cannot be reached") && text.contains("log of Ryvista"),
            "{text}"
        );
        assert!(!text.contains("invalid") && !text.contains("geheim"), "{text}");
    }
}

/// A database may refuse even its version to someone without a name. Then it is not open to everyone.
#[tokio::test]
async fn links_are_for_those_who_may_look_into_the_database() {
    let upstream = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let to = upstream.local_addr().unwrap();
    let router = Router::new().fallback(|| async { StatusCode::FORBIDDEN });
    tokio::spawn(async move { axum::serve(upstream, router).await });
    let file = std::env::temp_dir().join(format!("ryvista-links-{}.toml", std::process::id()));
    let text = format!(
        "url = 'https://logs.example.com'\n[[database]]\nname = 'anon'\nurl = 'http://{to}'\n\
         [[link]]\nname = 'Secret link'\nview = '#db=anon&index=x'\n"
    );
    std::fs::write(&file, text).unwrap();
    let (url, c) = start(&Database::default(), &["--config", file.to_str().unwrap()])
        .await
        .unwrap();
    std::fs::remove_file(file).unwrap();
    let info = c.get(format!("{url}/api/db/anon/info")).send().await.unwrap();
    assert_eq!(info.json::<Value>().await.unwrap(), json!({"state": "sign_in"}));
}

#[tokio::test]
async fn a_database_without_users_is_not_shown_to_everyone() {
    let db = Database::default();
    let (url, c) = start(&db, &["--listen", "0.0.0.0:0"]).await.unwrap();
    let info = c.get(format!("{url}/api/db/db/info")).send().await.unwrap();
    assert_eq!(info.status(), 403);
    assert!(info.text().await.unwrap().contains("--open-to-all"));
    assert_eq!(
        ask(&c, &format!("{url}/api/db/db/fields"), "", json!({"index": "a"}))
            .await
            .0,
        401
    );
    let any = json!({"db": "db", "user": "any", "password": "any"});
    assert!(ask(&c, &format!("{url}/api/login"), "", any).await.0.is_client_error());
    let (url, c) = start(&db, &["--listen", "0.0.0.0:0", "--open-to-all"]).await.unwrap();
    assert_eq!(
        ask(&c, &format!("{url}/api/db/db/fields"), "", json!({"index": "a"}))
            .await
            .0,
        200
    );
}

#[tokio::test]
async fn a_user_of_the_config_file_is_not_given_to_everyone_by_mistake() {
    let dir = std::env::temp_dir().join(format!("ryvista-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("password"), "secret\n").unwrap();
    let file = dir.join("config.toml");
    let text = format!(
        "[[database]]\nname = \"x\"\nurl = \"http://127.0.0.1:1\"\nuser = \"reader\"\npassword_file = {:?}\n",
        dir.join("password")
    );
    std::fs::write(&file, text).unwrap();
    let run = |args: &[&str]| {
        let all = ["--config", file.to_str().unwrap()]
            .into_iter()
            .chain(args.iter().copied())
            .map(String::from);
        let Args::Run(config) = parse(all).unwrap() else {
            unreachable!()
        };
        ryvista::app(&config)
    };
    assert!(run(&[]).is_ok());
    assert!(run(&["--listen", "0.0.0.0:80"]).is_err_and(|e| e.contains("--open-to-all")));
    assert!(run(&["--listen", "0.0.0.0:80", "--open-to-all"]).is_ok());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn long_answers_are_cut_and_redirects_not_followed() {
    let (url, c) = start(&Database::default(), &[]).await.unwrap();
    let post = |path: &str, body: Value| {
        c.post(format!("{url}/api/db/db/{path}"))
            .header("x-ryvista", "1")
            .json(&body)
    };
    let mut r = post("values", json!({"scope": {"index": "long"}, "field": "a"}))
        .send()
        .await
        .unwrap();
    let mut got = 0;
    let end = loop {
        match r.chunk().await {
            Ok(Some(piece)) => got += piece.len(),
            other => break other,
        }
    };
    assert!(end.is_err() && got <= ryvista::db::ANSWER, "{got}");
    let r = post("fields", json!({"index": "moved"})).send().await.unwrap();
    assert_eq!(r.status(), 502);
}

#[tokio::test]
async fn a_search_ends_when_the_page_goes_away() {
    let (given_up, mut told) = mpsc::unbounded_channel();
    let db = Database {
        given_up: Some(given_up),
        ..Default::default()
    };
    let (url, c) = start(&db, &[]).await.unwrap();
    let r = c.post(format!("{url}/api/db/db/values")).header("x-ryvista", "1");
    let r = r
        .json(&json!({"scope": {"index": "slow"}, "field": "a"}))
        .timeout(Duration::from_millis(300))
        .send()
        .await;
    assert!(r.is_err_and(|e| e.is_timeout()));
    tokio::time::timeout(Duration::from_secs(5), told.recv())
        .await
        .expect("the search goes on without a reader");
}

#[tokio::test]
async fn the_desktop_window_keeps_its_own_list() {
    let (db, users) = (
        Database::default(),
        Database {
            users: true,
            ..Default::default()
        },
    );
    let mut to = Vec::new();
    for d in [&db, &users] {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        to.push(format!("http://{}", l.local_addr().unwrap()));
        let router = Router::new().fallback(database).with_state(d.clone());
        tokio::spawn(async move { axum::serve(l, router).await });
    }
    let folder = std::env::temp_dir().join(format!("ryvista-own-{}", std::process::id()));
    let file = folder.join("desktop.json");
    let own = ryvista::own::Own::read(file.clone(), folder.join("files")).unwrap();
    let alerts = ryvista::alerts::Alerts::read(folder.join("alerts.json")).unwrap();
    let (key, port) = (own.key.clone(), own.port());
    assert!((20_000..32_000).contains(&port));
    let app = Arc::new(ryvista::desktop(own, alerts, Default::default()));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(ryvista::serve(listener, app.clone(), std::future::pending()));
    let updated = app.own.as_ref().unwrap();
    let stay = reqwest::redirect::Policy::none();
    let c = Client::builder().no_proxy().redirect(stay).build().unwrap();

    // another program on the computer gets nothing, not even the page
    for path in ["/", "/app.js", "/api/state", "/window/", "/window/abc"] {
        let r = c.get(format!("{url}{path}")).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::FORBIDDEN, "{path}");
    }
    let r = c.get(format!("{url}/window/{key}")).send().await.unwrap();
    assert_eq!(
        (r.status(), &r.headers()["location"]),
        (StatusCode::SEE_OTHER, &"/".parse().unwrap())
    );
    let window = r.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let state = async || {
        let r = c
            .get(format!("{url}/api/state"))
            .header("cookie", &window)
            .send()
            .await
            .unwrap();
        r.json::<Value>().await.unwrap()
    };
    assert_eq!(state().await["databases"], json!([]));

    let put = async |body: Value| ask(&c, &format!("{url}/api/databases"), &window, body).await;
    assert_eq!(
        put(json!({"name": " one ", "url": format!("{}/", to[0])})).await.0,
        StatusCode::OK
    );
    assert_eq!(put(json!({"name": "two", "url": to[1]})).await.0, StatusCode::OK);
    for bad in [
        json!({"name": "one", "url": to[1]}),
        json!({"name": "two", "url": to[1], "old": "one"}),
        json!({"name": "", "url": to[1]}),
        json!({"name": "x", "url": "localhost:9200"}),
        json!({"name": "x", "url": "https://a:b@localhost:9200"}),
        json!({"name": "x", "url": to[1], "ca_cert": "/no/such/file"}),
    ] {
        assert_eq!(put(bad.clone()).await.0, StatusCode::BAD_REQUEST, "{bad}");
    }
    assert_eq!(
        state().await["own"],
        json!([{"name": "one", "url": to[0]}, {"name": "two", "url": to[1]}])
    );

    // a login is for the address it was given to
    let login = json!({"db": "two", "user": "reader", "password": "secret"});
    let r = c
        .post(format!("{url}/api/login"))
        .header("x-ryvista", "1")
        .header("cookie", &window)
        .json(&login);
    let r = r.send().await.unwrap();
    let both = format!(
        "{window}; {}",
        r.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap()
    );
    let fields = async || {
        ask(&c, &format!("{url}/api/db/two/fields"), &both, json!({"index": "a"}))
            .await
            .0
    };
    assert_eq!(fields().await, StatusCode::OK);
    assert_eq!(
        put(json!({"name": "two", "url": format!("{}/other", to[1]), "old": "two"}))
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(fields().await, StatusCode::UNAUTHORIZED);

    // files: none is overwritten, and none goes anywhere else
    let long = "é".repeat(2 << 20);
    for (name, to) in [
        ("logs.csv", "logs.csv"),
        ("logs.csv", "logs (2).csv"),
        ("logs", "logs.txt"),
    ] {
        let r = c
            .post(format!("{url}/api/file/{name}"))
            .header("x-ryvista", "1")
            .header("cookie", &window);
        let r: Value = r.body(long.clone()).send().await.unwrap().json().await.unwrap();
        assert_eq!(r["path"], json!(folder.join("files").join(to)));
        assert!(std::fs::read_to_string(folder.join("files").join(to)).unwrap() == long);
    }
    for bad in ["..%2Fx.csv", ".profile", "a%5Cb.csv", "a%20b", "C:x"] {
        let r = ask(&c, &format!("{url}/api/file/{bad}"), &window, json!({})).await;
        assert_eq!(r.0, StatusCode::BAD_REQUEST, "{bad}");
    }
    assert_eq!(std::fs::read_dir(folder.join("files")).unwrap().count(), 3);

    // what is kept: the same after a new start, and a new key
    ask(
        &c,
        &format!("{url}/api/databases/remove"),
        &window,
        json!({"name": "one"}),
    )
    .await;
    assert_eq!(state().await["databases"], json!(["two"]));
    let own = ryvista::own::Own::read(file.clone(), folder.join("files")).unwrap();
    assert_eq!((own.port(), own.databases().len()), (port, 1));
    assert_ne!(own.key, key);

    // new versions: looked for until someone says no, and that is kept
    let read = async || {
        let r = c
            .get(format!("{url}/api/updates"))
            .header("cookie", &window)
            .send()
            .await
            .unwrap();
        r.json::<Value>().await.unwrap()
    };
    assert_eq!(read().await, json!({"on": true, "ready": null, "note": null}));
    let (status, said) = ask(&c, &format!("{url}/api/updates/restart"), &window, json!({})).await;
    assert!(
        status.is_client_error() && said["error"] == "There is no new version here",
        "{status} {said}"
    );
    updated.updates.restart_with(|| Err("no place for it".into()));
    updated.updates.set(ryvista::updates::Now {
        ready: Some("9.9.9".into()),
        note: None,
    });
    let (_, said) = ask(&c, &format!("{url}/api/updates/restart"), &window, json!({})).await;
    assert_eq!(said["error"], "no place for it");
    let (_, now) = ask(&c, &format!("{url}/api/updates"), &window, json!({"on": false})).await;
    assert_eq!(now, json!({"on": false, "ready": "9.9.9", "note": null}));
    tokio::time::timeout(Duration::from_secs(1), updated.updates.switched())
        .await
        .unwrap();
    assert!(
        !ryvista::own::Own::read(file.clone(), folder.join("files"))
            .unwrap()
            .wants_updates()
    );
    std::fs::write(&file, "{").unwrap();
    assert!(
        ryvista::own::Own::read(file.clone(), folder.join("files"))
            .unwrap()
            .databases()
            .is_empty()
    );
    assert!(folder.join("desktop.json.broken").exists());
    // what was saved stays, and people hear of the file
    let own = ryvista::own::Own::read(file.clone(), folder.join("files")).unwrap();
    assert!(own.views().is_none() && own.lost.is_empty());
    remove(&folder);

    // the program for the browser has no such list
    let (url, c) = start(&Database::default(), &[]).await.unwrap();
    let r = ask(
        &c,
        &format!("{url}/api/databases"),
        "",
        json!({"name": "x", "url": "http://a"}),
    )
    .await;
    assert_eq!(r.0, StatusCode::NOT_FOUND);
    let r = ask(&c, &format!("{url}/api/file/a.csv"), "", json!({})).await;
    assert_eq!(r.0, StatusCode::NOT_FOUND);
}

/// A mail server that takes one mail without encryption.
async fn mailbox() -> (u16, tokio::task::JoinHandle<String>) {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let run = tokio::spawn(async move {
        let (stream, _) = l.accept().await.unwrap();
        let (read, mut write) = stream.into_split();
        let mut lines = BufReader::new(read).lines();
        write.write_all(b"220 hello\r\n").await.unwrap();
        let (mut mail, mut data) = (String::new(), false);
        while let Some(line) = lines.next_line().await.unwrap() {
            mail.push_str(&line);
            mail.push('\n');
            let answer: &[u8] = match line.as_str() {
                "." => b"250 taken\r\n",
                _ if data => continue,
                "DATA" => b"354 go on\r\n",
                "QUIT" => b"221 bye\r\n",
                l if l.starts_with("EHLO") => b"250-here\r\n250 AUTH PLAIN\r\n",
                l if l.starts_with("AUTH") => b"235 you are\r\n",
                _ => b"250 ok\r\n",
            };
            data = line == "DATA";
            write.write_all(answer).await.unwrap();
            if line == "." {
                break;
            }
        }
        mail
    });
    (port, run)
}

#[tokio::test]
async fn alerts_ring_and_tell_everyone() {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let to = format!("http://{}", l.local_addr().unwrap());
    let db = Database::default();
    let asked = db.asked.clone();
    let router = Router::new().fallback(database).with_state(db);
    tokio::spawn(async move { axum::serve(l, router).await });
    let (port, mail) = mailbox().await;

    let folder = std::env::temp_dir().join(format!("ryvista-alerts-{}", std::process::id()));
    let own = ryvista::own::Own::read(folder.join("desktop.json"), folder.join("files")).unwrap();
    let mut alerts = ryvista::alerts::Alerts::read(folder.join("alerts.json")).unwrap();
    let (shown, mut window) = mpsc::unbounded_channel();
    alerts.tell = Some(Box::new(move |n| drop(shown.send(n.clone()))));
    let key = own.key.clone();
    let app = Arc::new(ryvista::desktop(own, alerts, Default::default()));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/api", listener.local_addr().unwrap());
    tokio::spawn(ryvista::serve(listener, app, std::future::pending()));
    let c = Client::builder().no_proxy().build().unwrap();
    let cookie = format!("ryvista-window={key}");
    let post = async |path: &str, body: Value| ask(&c, &format!("{url}/{path}"), &cookie, body).await;
    let list = async || {
        let r = c
            .get(format!("{url}/alerts"))
            .header("cookie", &cookie)
            .send()
            .await
            .unwrap();
        r.json::<Value>().await.unwrap()
    };

    assert_eq!(
        post("databases", json!({"name": "one", "url": to})).await.0,
        StatusCode::OK
    );
    let target = |name: &str, more: Value| {
        let mut t = json!({"name": name});
        t.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        json!({"new": t})
    };
    let bot = json!({"kind": "telegram", "token": "12:ab", "chat": "-5", "server": to});
    let post_box = json!({"kind": "mail", "server": "127.0.0.1", "port": port, "security": "none", "user": "u",
                          "password": "pw", "from": "a@b.example", "to": "c@d.example"});
    let web = json!({"kind": "web", "url": format!("{to}/hook/secret")});
    assert_eq!(
        post("targets/try", target("bot", bot.clone())).await,
        (StatusCode::OK, json!({}))
    );
    for (name, way) in [("bot", bot), ("box", post_box), ("web", web)] {
        assert_eq!(post("targets", target(name, way)).await, (StatusCode::OK, json!({})));
    }
    let alert = |name: &str, index: &str| {
        json!({"new": {"name": name, "on": true, "db": "one", "index": index, "query": "level:error", "time_field": "t",
               "filters": [{"op": "is", "field": "a", "value": 1}], "metric": {"op": "count"}, "above": true, "limit": 100,
               "last_ms": 300_000, "every_ms": 10_000, "send": ["bot", "box", "web"], "view": "#db=one"}})
    };
    assert_eq!(
        post("alerts", alert("Errors", "ringing")).await,
        (StatusCode::OK, json!({}))
    );
    assert_eq!(
        post("alerts", alert("Errors", "quiet")).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(post("alerts", alert("Quiet", "quiet")).await.0, StatusCode::OK);

    let text = "132 documents in the last 5 minutes, more than 100";
    let notice = tokio::time::timeout(Duration::from_secs(5), window.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (notice.title.as_str(), notice.text.as_str(), notice.link),
        ("Errors", text, None)
    );
    let mail = tokio::time::timeout(Duration::from_secs(5), mail)
        .await
        .unwrap()
        .unwrap();
    assert!(
        mail.contains("Content-Type: text/plain; charset=utf-8") && mail.contains("Message-ID: <"),
        "{mail}"
    );
    assert!(
        mail.contains("Subject: Errors") && mail.contains(text) && mail.contains("RCPT TO:<c@d.example>"),
        "{mail}"
    );
    let sent = async |path: &str| {
        for _ in 0..100 {
            let all: Vec<_> = asked
                .lock()
                .unwrap()
                .iter()
                .filter(|(p, _)| p == path)
                .cloned()
                .collect();
            if let Some((_, body)) = all.last().filter(|(_, b)| b.contains("Errors")) {
                return serde_json::from_str::<Value>(body).unwrap();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("nothing came to {path}");
    };
    assert_eq!(
        sent("POST /bot12:ab/sendMessage").await["text"],
        format!("Errors\n{text}")
    );
    assert_eq!(sent("POST /hook/secret").await["message"], text);

    // (the second one may not have been looked at yet)
    let mut all = list().await;
    for _ in 0..100 {
        if all["alerts"][1]["status"]["state"] != "new" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        all = list().await;
    }
    let states: Vec<_> = all["alerts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["status"]["state"].clone())
        .collect();
    assert_eq!(states, ["ringing", "quiet"]);
    let text = all.to_string();
    assert!(
        !text.contains("12:ab") && !text.contains("\"pw\"") && !text.contains("secret"),
        "{text}"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(folder.join("alerts.json"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    // a target that goes is no longer asked for by any alert; its name can change
    let renamed = json!({"old": "web", "new": {"name": "hook", "kind": "web", "url": ""}});
    assert_eq!(post("targets", renamed).await, (StatusCode::OK, json!({})));
    assert_eq!(post("targets/remove", json!({"name": "box"})).await.0, StatusCode::OK);
    assert_eq!(list().await["alerts"][0]["alert"]["send"], json!(["bot", "hook"]));
    assert_eq!(post("alerts/remove", json!({"name": "Errors"})).await.0, StatusCode::OK);
    assert_eq!(list().await["alerts"].as_array().unwrap().len(), 1);
    remove(&folder);
}

/// Alerts of a config file, all in one database, and a web address that hears of them.
async fn watched(db: &Database, alerts: &str) -> (String, Client) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let to = format!("http://{}", l.local_addr().unwrap());
    let router = Router::new().fallback(database).with_state(db.clone());
    tokio::spawn(async move { axum::serve(l, router).await });
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let file = std::env::temp_dir().join(format!("ryvista-watched-{}-{n}.toml", std::process::id()));
    let text = format!(
        "[[database]]\nname = 'db'\nurl = '{to}'\n[[send]]\nname = 'late'\nkind = 'web'\nurl = '{to}/late'\n{alerts}"
    );
    std::fs::write(&file, text).unwrap();
    let args = ["--config".to_string(), file.to_str().unwrap().to_string()];
    let Args::Run(config) = parse(args).unwrap() else {
        unreachable!()
    };
    std::fs::remove_file(file).unwrap();
    let app = Arc::new(ryvista::app(&config).unwrap());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(ryvista::serve(listener, app, std::future::pending()));
    (url, Client::builder().no_proxy().build().unwrap())
}

#[tokio::test]
async fn a_late_message_is_not_lost_and_comes_in_its_order() {
    let db = Database::default();
    *db.busy.lock().unwrap() = 1;
    *db.count.lock().unwrap() = 9;
    let alert = "[[alert]]\nname = 'Many'\ndatabase = 'db'\nindex = 'counted'\nmore_than = 5\nlast = '1m'\nevery = '10s'\nsend = ['late']\n";
    let (_, _) = watched(&db, alert).await;
    let told = async |n: usize| {
        for _ in 0..300 {
            let all = db.asked.lock().unwrap().clone();
            let all: Vec<Value> = (all.iter())
                .filter(|(p, _)| p == "POST /late")
                .map(|(_, b)| serde_json::from_str(b).unwrap())
                .collect();
            if all.len() == n {
                return all[n - 1].clone();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("there was no message {n}");
    };
    // the first time nobody takes it, and after five seconds it comes again
    assert_eq!(told(1).await["title"], "Many");
    *db.count.lock().unwrap() = 1;
    assert_eq!(told(2).await["title"], "Many");
    assert_eq!(told(3).await["title"], "Over: Many");
}

#[tokio::test]
async fn a_silent_database_holds_up_only_its_own_alerts() {
    let (db, still) = (Database::default(), Database::default());
    *db.count.lock().unwrap() = 1;
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let other = format!("http://{}", l.local_addr().unwrap());
    let router = Router::new().fallback(database).with_state(still.clone());
    tokio::spawn(async move { axum::serve(l, router).await });
    let mut all = format!("[[database]]\nname = 'still'\nurl = '{other}'\n");
    for (i, (base, index)) in [("still", "silent"); 10]
        .into_iter()
        .chain([("db", "counted"), ("db", "nothing-*")])
        .enumerate()
    {
        all += &format!(
            "[[alert]]\nname = 'a{i}'\ndatabase = '{base}'\nindex = '{index}'\ntime_field = 't'\nless_than = 0\nlast = '1m'\nevery = '10s'\n"
        );
    }
    let (url, c) = watched(&db, &all).await;
    let mut seen = Value::Null;
    for _ in 0..100 {
        seen = c
            .get(format!("{url}/api/alerts"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if seen["alerts"][10]["status"]["state"] == "quiet" && seen["alerts"][11]["status"]["state"] == "quiet" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let status = |i: usize| &seen["alerts"][i]["status"];
    assert_eq!(
        (&status(0)["state"], &status(10)["state"]),
        (&json!("new"), &json!("quiet"))
    );
    // and what does not exist is told
    assert_eq!(
        (&status(10)["warning"], &status(11)["warning"]),
        (&json!(""), &json!("there is no index nothing-* now"))
    );
}

#[tokio::test]
async fn without_alerts_in_the_file_there_are_none() {
    let (url, c) = start(&Database::default(), &[]).await.unwrap();
    let state: Value = c
        .get(format!("{url}/api/state"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(state["alerts"], false);
    let target = json!({"new": {"name": "x", "kind": "web", "url": "http://127.0.0.1:1/"}});
    for path in ["targets", "targets/try", "alerts/remove"] {
        let body = if path == "alerts/remove" {
            json!({"name": "x"})
        } else {
            target.clone()
        };
        assert_eq!(
            ask(&c, &format!("{url}/api/{path}"), "", body).await.0,
            StatusCode::NOT_FOUND,
            "{path}"
        );
    }
}

#[tokio::test]
async fn nothing_is_changed_where_it_was_not_switched_on() {
    let change = json!({"do": "delete_index", "index": "a"});
    for (flags, status) in [(&[][..], StatusCode::FORBIDDEN), (&["--manage"][..], StatusCode::OK)] {
        let db = Database::default();
        let (url, c) = start(&db, flags).await.unwrap();
        let asked = || {
            db.asked
                .lock()
                .unwrap()
                .iter()
                .filter(|(p, _)| p == "DELETE /a")
                .count()
        };
        let info: Value = c
            .get(format!("{url}/api/db/db/info"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(info["manage"], status == StatusCode::OK, "{info}");
        // another page in the same browser cannot send this header
        let plain = c
            .post(format!("{url}/api/db/db/manage"))
            .json(&change)
            .send()
            .await
            .unwrap();
        assert!(plain.status().is_client_error());
        assert_eq!(asked(), 0);
        assert_eq!(
            ask(&c, &format!("{url}/api/db/db/manage"), "", change.clone()).await.0,
            status
        );
        assert_eq!(asked(), usize::from(status == StatusCode::OK));
        let users = c.get(format!("{url}/api/db/db/manage/users")).send().await.unwrap();
        assert_eq!(users.status(), status);
    }
}

#[tokio::test]
async fn on_a_server_only_those_who_signed_in_change_things() {
    let db = Database::default();
    let (url, c) = start(&db, &["--manage", "--open-to-all", "--listen", "0.0.0.0:0"])
        .await
        .unwrap();
    let api = format!("{url}/api/db/db");
    let info: Value = c.get(format!("{api}/info")).send().await.unwrap().json().await.unwrap();
    assert_eq!((&info["state"], &info["manage"]), (&json!("ready"), &json!(false)));
    let change = json!({"do": "delete_index", "index": "a"});
    assert_eq!(
        ask(&c, &format!("{api}/manage"), "", change).await.0,
        StatusCode::FORBIDDEN
    );
    let users = c.get(format!("{api}/manage/users")).send().await.unwrap();
    assert_eq!(users.status(), StatusCode::FORBIDDEN);
    assert!(!db.asked.lock().unwrap().iter().any(|(p, _)| p.starts_with("DELETE")));
}

#[tokio::test]
async fn an_alert_waits_for_the_sign_in() {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let to = format!("http://{}", l.local_addr().unwrap());
    let db = Database {
        users: true,
        ..Default::default()
    };
    let router = Router::new().fallback(database).with_state(db);
    tokio::spawn(async move { axum::serve(l, router).await });
    let folder = std::env::temp_dir().join(format!("ryvista-waits-{}", std::process::id()));
    let own = ryvista::own::Own::read(folder.join("desktop.json"), folder.join("files")).unwrap();
    let mut alerts = ryvista::alerts::Alerts::read(folder.join("alerts.json")).unwrap();
    let (shown, mut window) = mpsc::unbounded_channel();
    alerts.tell = Some(Box::new(move |n| drop(shown.send(n.title.clone()))));
    let key = own.key.clone();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/api", listener.local_addr().unwrap());
    let app = Arc::new(ryvista::desktop(own, alerts, Default::default()));
    tokio::spawn(ryvista::serve(listener, app, std::future::pending()));
    let c = Client::builder().no_proxy().build().unwrap();
    let cookie = format!("ryvista-window={key}");
    let post = async |path: &str, body: Value| ask(&c, &format!("{url}/{path}"), &cookie, body).await;
    assert_eq!(
        post("databases", json!({"name": "one", "url": to})).await.0,
        StatusCode::OK
    );
    let alert = json!({"new": {"name": "Errors", "on": true, "db": "one", "index": "ringing", "time_field": "t",
        "metric": {"op": "count"}, "above": true, "limit": 100, "last_ms": 60_000, "every_ms": 3_600_000}});
    assert_eq!(post("alerts", alert).await, (StatusCode::OK, json!({})));
    let status = async || {
        for _ in 0..100 {
            let r = c
                .get(format!("{url}/alerts"))
                .header("cookie", &cookie)
                .send()
                .await
                .unwrap();
            let s = r.json::<Value>().await.unwrap()["alerts"][0]["status"].clone();
            if s["state"] != "new" {
                return s;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("it was not checked");
    };
    assert_eq!(status().await["error"], "sign in to one first");
    // (the next check would be in an hour)
    let login = json!({"db": "one", "user": "reader", "password": "secret"});
    assert_eq!(post("login", login).await.0, StatusCode::OK);
    let told = tokio::time::timeout(Duration::from_secs(5), window.recv())
        .await
        .unwrap();
    assert_eq!(told.as_deref(), Some("Errors"));
    remove(&folder);
}

#[tokio::test]
async fn a_file_only_adds_documents() {
    let piece = json!({"index": "filled", "docs": [{"n": 1}, {"n": "x"}], "last": true});
    let db = Database::default();
    let (url, c) = start(&db, &[]).await.unwrap();
    let (status, _) = ask(&c, &format!("{url}/api/db/db/load"), "", piece.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(db.asked.lock().unwrap().iter().all(|(p, _)| !p.contains("filled")));

    let (url, c) = start(&db, &["--manage"]).await.unwrap();
    let load = format!("{url}/api/db/db/load");
    db.asked.lock().unwrap().clear();
    let (status, told) = ask(&c, &load, "", piece).await;
    let reasons = ["failed to parse field [n]: no number"];
    assert_eq!(
        (status, told),
        (StatusCode::OK, json!({"written": 1, "failed": 1, "reasons": reasons}))
    );
    let asked: Vec<_> = db.asked.lock().unwrap().clone();
    let lines = "{\"create\":{}}\n{\"n\":1}\n{\"create\":{}}\n{\"n\":\"x\"}\n";
    let wanted = [("POST /filled/_bulk", lines), ("POST /filled/_refresh", "")];
    assert_eq!(asked, wanted.map(|(p, b)| (p.to_string(), b.to_string())));
    // what is written is written, also where the database does not show it at once
    for (index, note) in [("closed", false), ("broken", true)] {
        let (status, told) = ask(&c, &load, "", json!({"index": index, "docs": [{}], "last": true})).await;
        assert_eq!((status, &told["written"]), (StatusCode::OK, &json!(1)), "{index}");
        assert_eq!(told["note"].is_string(), note, "{told}");
    }
    // longer than other requests may be, and never to another place
    let long = json!({"index": "filled", "docs": [{"n": "a".repeat(1 << 20)}], "last": false});
    assert_eq!(ask(&c, &load, "", long).await.0, StatusCode::OK);
    db.asked.lock().unwrap().clear();
    for index in ["a/b", "../x", "x?pipeline=y", ".hidden", ""] {
        let (status, _) = ask(&c, &load, "", json!({"index": index, "docs": [{}], "last": true})).await;
        assert_ne!(status, StatusCode::OK, "{index}");
    }
    // (a name is one part of the address, whatever is in it; the database then says that it is none)
    let asked: Vec<_> = db.asked.lock().unwrap().iter().map(|(p, _)| p.clone()).collect();
    for p in &asked {
        assert_eq!((p.matches('/').count(), p.contains('?')), (2, false), "{asked:?}");
    }
}

#[tokio::test]
async fn log_files_are_followed() {
    let db = Database::default();
    let upstream = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let to = format!("http://{}", upstream.local_addr().unwrap());
    let router = Router::new().fallback(database).with_state(db.clone());
    tokio::spawn(async move { axum::serve(upstream, router).await });
    let folder = std::env::temp_dir().join(format!("ryvista-follow-{}", std::process::id()));
    std::fs::create_dir_all(folder.join("logs")).unwrap();
    let log = folder.join("logs").join("shop.log");
    let add = |text: &str| {
        use std::io::Write;
        let mut f = std::fs::File::options().create(true).append(true).open(&log).unwrap();
        f.write_all(text.as_bytes()).unwrap();
    };
    add("2027-01-01T10:00:00Z ERROR a\n\tat b\n{\"n\": \"x\", \"time\": \"2027-01-01T10:00:01Z\"}\n{\"n\": 2}\n");
    let begin = async || {
        let own = ryvista::own::Own::read(folder.join("desktop.json"), folder.join("files")).unwrap();
        let alerts = ryvista::alerts::Alerts::read(folder.join("alerts.json")).unwrap();
        let files = (folder.join("follow.json"), folder.join("places.json"));
        let follows = ryvista::follow::Follows::read(files.0, files.1).unwrap();
        let cookie = format!("ryvista-window={}", own.key);
        let app = Arc::new(ryvista::desktop(own, alerts, follows));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/api", listener.local_addr().unwrap());
        let task = tokio::spawn(ryvista::serve(listener, app, std::future::pending()));
        (task, url, cookie)
    };
    let c = Client::builder().no_proxy().build().unwrap();
    let (task, url, cookie) = begin().await;
    let path = log.to_str().unwrap();
    let follow = json!({"on": true, "db": "one", "path": path, "index": "logs-shop", "from_start": true});
    let named = json!({"db": "one", "path": path, "index": "logs-shop"});
    let post = async |path: &str, body: &Value| ask(&c, &format!("{url}/{path}"), &cookie, body.clone()).await;
    let (_, seen) = post("follow/look", &json!({"path": path})).await;
    assert_eq!(
        (seen["files"].as_u64(), seen["docs"][0]["level"].as_str()),
        (Some(1), Some("error"))
    );
    let (_, seen) = post("follow/look", &json!({"path": folder.join("logs")})).await;
    assert_eq!(seen["entries"][0]["name"], "shop.log");
    // only where changes were allowed
    post("databases", &json!({"name": "one", "url": to})).await;
    assert_eq!(post("follow", &follow).await.0, StatusCode::FORBIDDEN);
    post(
        "databases",
        &json!({"old": "one", "name": "one", "url": to, "manage": true}),
    )
    .await;
    // (the first answer takes one document and refuses the others)
    *db.busy.lock().unwrap() = 1;
    assert_eq!(post("follow", &follow).await.0, StatusCode::OK);
    let until = async |n: usize| {
        for _ in 0..150 {
            if db.kept.lock().unwrap().len() >= n {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        let kept: Vec<Value> = db.kept.lock().unwrap().values().cloned().collect();
        assert_eq!(kept.len(), n, "{kept:?}");
        kept
    };
    let kept = until(3).await;
    let find = |text: &str| kept.iter().find(|d| d.to_string().contains(text)).unwrap();
    assert_eq!(find("at b")["message"], "2027-01-01T10:00:00Z ERROR a\n\tat b");
    // what does not fit is there as text, with its time
    assert_eq!(find("10:00:01")["@timestamp"], "2027-01-01T10:00:01.000Z");
    assert!(find("10:00:01")["message"].as_str().unwrap().contains("\"n\": \"x\""));
    let from = &find("\"n\":2")["ryvista"];
    assert_eq!((&from["follow"], &from["file"]), (&json!(path), &json!(path)));
    let asked = db.asked.lock().unwrap().clone();
    let made = asked.iter().find(|a| a.0 == "PUT /logs-shop").unwrap();
    assert!(made.1.contains("\"date_detection\":false"));
    let status = async |url: &str, cookie: &str| -> Value {
        let r = c
            .get(format!("{url}/follow"))
            .header("cookie", cookie)
            .send()
            .await
            .unwrap();
        r.json().await.unwrap()
    };
    let now = &status(&url, &cookie).await["follows"][0];
    assert_eq!(
        (&now["written"], &now["left"], &now["status"]["error"]),
        (&json!(3), &json!(0), &json!(""))
    );
    // a new start goes on where the last one ended
    task.abort();
    add("{\"n\": 3}\n");
    let (_task, url, cookie) = begin().await;
    until(4).await;
    // from the beginning again: nothing is there twice, and what was deleted comes back
    db.kept.lock().unwrap().pop_first();
    let post = async |path: &str, body: &Value| ask(&c, &format!("{url}/{path}"), &cookie, body.clone()).await;
    assert_eq!(post("follow/again", &named).await.0, StatusCode::OK);
    until(4).await;
    // nothing is deleted because a number was changed: someone has to say so
    let deleted = || {
        db.asked
            .lock()
            .unwrap()
            .iter()
            .any(|a| a.0.contains("_delete_by_query"))
    };
    let keep = |days: Option<u32>, sure: bool| {
        let mut f = follow.clone();
        f["keep_days"] = json!(days);
        f["delete_older"] = json!(sure);
        f
    };
    let (status_, said) = post("follow", &keep(Some(30), false)).await;
    assert!(
        status_ == 400 && said["error"].as_str().unwrap().contains("kept longer"),
        "{said}"
    );
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(!deleted());
    assert_eq!(post("follow", &keep(Some(30), true)).await.0, StatusCode::OK);
    until(4).await;
    assert!(deleted());
    assert_eq!(post("follow", &keep(Some(7), false)).await.0, StatusCode::BAD_REQUEST);
    for days in [Some(30), Some(90), None] {
        assert_eq!(post("follow", &keep(days, false)).await.0, StatusCode::OK, "{days:?}");
    }
    assert_eq!(post("follow/remove", &named).await.0, StatusCode::OK);
    add("{\"n\": 4}\n");
    tokio::time::sleep(Duration::from_millis(1500)).await;
    until(4).await;
    assert_eq!(status(&url, &cookie).await["follows"], json!([]));
    // a database with users: it waits for the sign-in, and then goes on at once
    let guarded = Database {
        users: true,
        ..Default::default()
    };
    let upstream = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let to = format!("http://{}", upstream.local_addr().unwrap());
    let router = Router::new().fallback(database).with_state(guarded.clone());
    tokio::spawn(async move { axum::serve(upstream, router).await });
    post("databases", &json!({"name": "two", "url": to, "manage": true})).await;
    post(
        "follow",
        &json!({"on": true, "db": "two", "path": path, "index": "a", "from_start": true}),
    )
    .await;
    for n in 0.. {
        let said = status(&url, &cookie).await["follows"][0]["status"]["error"].clone();
        if said == "Sign in to two first" {
            break;
        }
        assert!(n < 300, "{said}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let sign_in = json!({"db": "two", "user": "reader", "password": "secret"});
    assert_eq!(post("login", &sign_in).await.0, StatusCode::OK);
    for n in 0.. {
        let there = guarded.kept.lock().unwrap().len();
        if there == 5 {
            break;
        }
        assert!(n < 300, "{there}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    remove(&folder);
}

/// A page of a server shows no files of it, and sets nothing.
#[tokio::test]
async fn files_of_a_server_are_its_own() {
    let (url, c) = start(&Database::default(), &["--manage"]).await.unwrap();
    for (path, body) in [
        ("look", json!({"path": "/"})),
        ("remove", json!({"db": "db", "path": "/a", "index": "a"})),
        ("again", json!({"db": "db", "path": "/a", "index": "a"})),
        (
            "",
            json!({"on": true, "db": "db", "path": "/a.log", "index": "a", "from_start": true}),
        ),
        (
            "",
            json!({"on": true, "db": "db", "path": "no path", "index": "a", "from_start": true}),
        ),
    ] {
        let to = format!("{url}/api/follow/{path}");
        let (status, _) = ask(&c, to.trim_end_matches('/'), "", body).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
    }
}

/// Stands in for ssh: passes connections on, or says what ssh says when it cannot.
#[cfg(unix)]
const SSH: &str = r#"#!/usr/bin/env python3
import os, socket, sys, threading, time
a = sys.argv[1:]
open(sys.argv[0] + ".log", "a").write(" ".join(a) + chr(10))
if os.getsid(0) != os.getpid() or os.environ.get("SSH_ASKPASS_REQUIRE") != "never":
    sys.exit("somebody could be asked")
if a[-1] == "locked":
    sys.exit("me@locked: Permission denied (publickey).")
if a[-1] == "old" and "ForkAfterAuthentication=no" in a:
    sys.exit("command-line: line 0: Bad configuration option: forkafterauthentication")
if a[-1] == "slow":
    time.sleep(1)
at, to, to_port = a[a.index("-L") + 1].split(":")
def copy(x, y):
    try:
        while data := x.recv(65536):
            y.sendall(data)
    except OSError:
        pass
    y.close()
l = socket.socket(socket.AF_UNIX)
l.bind(at)
l.listen()
while True:
    c, _ = l.accept()
    d = socket.create_connection((to, int(to_port)))
    threading.Thread(target=copy, args=(c, d), daemon=True).start()
    threading.Thread(target=copy, args=(d, c), daemon=True).start()
"#;

#[cfg(unix)]
#[tokio::test]
async fn a_database_behind_a_server() {
    use std::os::unix::fs::PermissionsExt;
    let upstream = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = upstream.local_addr().unwrap().port();
    let router = Router::new().fallback(database).with_state(Database::default());
    tokio::spawn(async move { axum::serve(upstream, router).await });
    let folder = std::env::temp_dir().join(format!("ryvista-ssh-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let ssh = folder.join("ssh");
    std::fs::write(&ssh, SSH).unwrap();
    std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
    // (a port that was free a moment ago)
    let own = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap();
    let config = folder.join("c.toml");
    let entry = |name: &str, server: &str| {
        format!("[[database]]\nname = '{name}'\nurl = 'http://127.0.0.1:{port}'\nssh = '{server}'\n")
    };
    let text = format!(
        "listen = '{own}'\n{}{}{}{}",
        entry("far", "me@web:2222"),
        entry("shut", "locked"),
        entry("late", "slow"),
        entry("old", "old")
    );
    std::fs::write(&config, text).unwrap();
    let path = format!("{}:{}", folder.display(), std::env::var("PATH").unwrap());
    /// (a test that fails leaves no program behind)
    struct Program(std::process::Child);
    impl Drop for Program {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let program = std::process::Command::new(env!("CARGO_BIN_EXE_ryvista"))
        .args(["--no-browser", "--config"])
        .arg(&config)
        .env("PATH", path)
        .stdout(std::process::Stdio::null())
        .spawn();
    let program = Program(program.unwrap());
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let c = Client::builder().no_proxy().build().unwrap();
    let info = async |db: &str| -> (StatusCode, Value) {
        for _ in 0..100 {
            if let Ok(r) = c.get(format!("http://{own}/api/db/{db}/info")).send().await {
                return (r.status(), r.json().await.unwrap());
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the program does not answer");
    };
    let started = || {
        let log = std::fs::read_to_string(folder.join("ssh.log")).unwrap();
        log.lines().map(String::from).collect::<Vec<_>>()
    };
    // one tunnel for everyone who comes at once
    let (a, b, d) = tokio::join!(info("far"), info("far"), info("far"));
    assert!([a, b, d].iter().all(|x| x.0 == StatusCode::OK));
    let log = started();
    assert_eq!(log.len(), 1, "{log:?}");
    assert!(log[0].ends_with("-p 2222 -- me@web") && log[0].contains("BatchMode=yes"));
    assert!(log[0].contains(&format!(":127.0.0.1:{port} ")), "{log:?}");
    // nobody else gets to the end of it on this computer
    let ends = || -> Vec<std::path::PathBuf> {
        let all = started().into_iter().filter_map(|l| {
            let at = l.split_once("-L ")?.1.split_once(':')?.0.to_string();
            Some(std::path::Path::new(&at).parent()?.to_path_buf())
        });
        all.collect()
    };
    let mode = std::fs::metadata(&ends()[0]).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700);
    let (status, v) = info("shut").await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    let why = v["error"].as_str().unwrap();
    assert!(
        why.contains("Permission denied (publickey)") && why.contains("terminal"),
        "{why}"
    );
    // a page that does not wait for its answer leaves what it has begun to the next one
    for _ in 0..8 {
        assert!(
            tokio::time::timeout(Duration::from_millis(100), info("late"))
                .await
                .is_err()
        );
    }
    assert_eq!(info("late").await.0, StatusCode::OK);
    let of = |name: &str| started().iter().filter(|l| l.ends_with(name)).count();
    assert_eq!(of("-- slow"), 1);
    // an ssh that does not know a setting is started without it, and no other one is asked again
    assert!(started().iter().all(|l| l.contains("ForkAfterAuthentication=no")));
    assert_eq!((info("old").await.0, of("-- old")), (StatusCode::OK, 2));
    // a tunnel that broke is opened again
    let ours = |signal: &str| {
        let what = format!("{} -N", ssh.display());
        let out = std::process::Command::new("pkill").args([signal, "-f", &what]).status();
        out.unwrap().success()
    };
    // (and who waited for an answer hears of it at once, also when the next tunnel takes its time)
    let waiting = async {
        let r = c
            .post(format!("http://{own}/api/db/late/chart"))
            .header("x-ryvista", "1");
        let body = json!({"scope": {"index": "silent", "time": {"field": "t", "from": 0, "to": 1000}},
            "metric": {"op": "count"}});
        let r = r.json(&body).send().await.unwrap();
        (r.status(), std::time::Instant::now())
    };
    let next = async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(ours("-KILL"));
        let began = std::time::Instant::now();
        assert_eq!(info("late").await.0, StatusCode::OK);
        assert!(began.elapsed() > Duration::from_secs(1));
        began
    };
    let (told, began) = tokio::join!(waiting, next);
    assert_eq!(told.0, StatusCode::BAD_GATEWAY);
    assert!(told.1 - began < Duration::from_millis(700), "{:?}", told.1 - began);
    // nothing remembers the number of one that ended, which may soon be that of another program
    let far = ends()[0].clone();
    let guard = |f: &std::path::Path| {
        let out = std::process::Command::new("pgrep").arg("-f").arg(f).output();
        !out.unwrap().stdout.is_empty()
    };
    assert!(!guard(&far) && !far.exists());
    assert_eq!(info("far").await.0, StatusCode::OK);
    assert!(ours("-0"));
    // someone has tidied up the folder for temporary files
    let (n, at) = (of("-- me@web"), ends().pop().unwrap());
    assert!(guard(&at));
    std::fs::remove_file(at.join("s")).unwrap();
    assert_eq!((info("far").await.0, of("-- me@web")), (StatusCode::OK, n + 1));
    // and none is left, however the program ends
    drop(program);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!ours("-0"));
    assert!(ends().len() >= 3 && ends().iter().all(|f| !f.exists()), "{:?}", ends());
    remove(&folder);
}

/// The program of the window with a folder of its own, and a database it may change.
struct Window {
    folder: std::path::PathBuf,
    db: Database,
    client: Client,
    url: String,
    cookie: String,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl Window {
    async fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("ryvista-{name}-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("logs")).unwrap();
        let mut w = Self {
            folder,
            db: Database::default(),
            client: {
                let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
                Client::builder().no_proxy().build().unwrap()
            },
            url: String::new(),
            cookie: String::new(),
            task: None,
        };
        w.begin().await;
        let to = w.upstream().await;
        w.post("databases", json!({"name": "one", "url": to, "manage": true}))
            .await;
        w
    }

    async fn upstream(&self) -> String {
        let upstream = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let to = format!("http://{}", upstream.local_addr().unwrap());
        let router = Router::new().fallback(database).with_state(self.db.clone());
        tokio::spawn(async move { axum::serve(upstream, router).await });
        to
    }

    async fn end(&mut self) {
        if let Some(t) = self.task.take() {
            t.abort();
            let _ = t.await;
        }
    }

    /// Starts the program, as if it had been closed.
    async fn begin(&mut self) {
        self.end().await;
        let file = |n: &str| self.folder.join(n);
        let own = ryvista::own::Own::read(file("desktop.json"), file("files")).unwrap();
        let alerts = ryvista::alerts::Alerts::read(file("alerts.json")).unwrap();
        let follows = ryvista::follow::Follows::read(file("follow.json"), file("places.json")).unwrap();
        self.cookie = format!("ryvista-window={}", own.key);
        let app = Arc::new(ryvista::desktop(own, alerts, follows));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        self.url = format!("http://{}/api", listener.local_addr().unwrap());
        self.task = Some(tokio::spawn(async move {
            let _ = ryvista::serve(listener, app, std::future::pending()).await;
        }));
    }

    async fn post(&self, path: &str, body: Value) -> (StatusCode, Value) {
        ask(&self.client, &format!("{}/{path}", self.url), &self.cookie, body).await
    }

    async fn get(&self, path: &str) -> Value {
        let r = self
            .client
            .get(format!("{}/{path}", self.url))
            .header("cookie", &self.cookie);
        r.send().await.unwrap().json().await.unwrap()
    }

    fn log(&self, name: &str) -> String {
        self.folder.join("logs").join(name).to_str().unwrap().into()
    }

    fn add(&self, name: &str, text: &str) {
        use std::io::Write;
        let mut f = std::fs::File::options()
            .create(true)
            .append(true)
            .open(self.log(name))
            .unwrap();
        f.write_all(text.as_bytes()).unwrap();
    }

    fn follow(&self, name: &str, index: &str) -> Value {
        json!({"on": true, "db": "one", "path": self.log(name), "index": index, "from_start": true})
    }

    /// Waits until so many documents were written, and sees that no more come.
    async fn until(&self, n: usize) -> Vec<Value> {
        for _ in 0..200 {
            if self.db.kept.lock().unwrap().len() >= n {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        tokio::time::sleep(Duration::from_millis(1200)).await;
        let kept: Vec<Value> = self.db.kept.lock().unwrap().values().cloned().collect();
        assert_eq!(kept.len(), n);
        kept
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

fn numbered(from: usize, to: usize) -> String {
    (from..to).map(|n| format!("{{\"n\": {n}}}\n")).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn files_are_known_again() {
    let mut w = Window::new("known").await;
    w.add("a.log", &numbered(0, 3));
    w.post("follow", w.follow("a.log", "logs")).await;
    w.until(3).await;
    // followed no longer, and once more
    let named = json!({"db": "one", "path": w.log("a.log"), "index": "logs"});
    assert_eq!(w.post("follow/remove", named.clone()).await.0, StatusCode::OK);
    w.add("a.log", &numbered(3, 4));
    w.begin().await;
    assert_eq!(w.post("follow", w.follow("a.log", "logs")).await.0, StatusCode::OK);
    w.until(4).await;
    // the same under another name of the database, for an alert too
    let alert = json!({"name": "a", "on": true, "db": "one", "index": "logs", "time_field": "@timestamp",
        "metric": {"op": "count"},
        "last_ms": 60_000, "every_ms": 600_000, "above": true, "limit": 5, "send": []});
    let (status, said) = w.post("alerts", json!({"new": alert})).await;
    assert_eq!(status, StatusCode::OK, "{said}");
    let to = w.get("state").await["own"][0]["url"].clone();
    let two = json!({"old": "one", "name": "two", "url": to, "manage": true});
    assert_eq!(w.post("databases", two).await.0, StatusCode::OK);
    w.add("a.log", &numbered(4, 5));
    w.until(5).await;
    assert_eq!(w.get("follow").await["follows"][0]["follow"]["db"], "two");
    assert_eq!(w.get("alerts").await["alerts"][0]["alert"]["db"], "two");
    // it does not go without a word about what needs it
    let (status, said) = w.post("databases/remove", json!({"name": "two"})).await;
    let said = said["error"].as_str().unwrap().to_string();
    assert!(
        status == StatusCode::CONFLICT && said.contains("the alert \"a\"") && said.contains("a.log"),
        "{said}"
    );
    assert_eq!(w.get("state").await["own"][0]["name"], "two");
    let (status, _) = w
        .post("databases/remove", json!({"name": "two", "with_all": true}))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(w.get("follow").await["follows"], json!([]));
    assert_eq!(w.get("alerts").await["alerts"], json!([]));
}

/// An index that takes nothing is not the fault of the lines: they wait for it.
#[tokio::test(flavor = "multi_thread")]
async fn lines_wait_for_a_closed_index() {
    let w = Window::new("shut").await;
    *w.db.shut.lock().unwrap() = true;
    w.add("a.log", &numbered(0, 30));
    w.post("follow", w.follow("a.log", "logs")).await;
    for n in 0.. {
        let status = w.get("follow").await["follows"][0]["status"].clone();
        if status["error"].as_str().is_some_and(|e| e.contains("closed")) {
            break;
        }
        assert!(n < 200, "{status}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    w.until(0).await;
    *w.db.shut.lock().unwrap() = false;
    w.until(30).await;
}

/// The one that came second waits until the first one ends, and goes on from there.
#[tokio::test(flavor = "multi_thread")]
async fn two_programs_do_not_read_the_same_files() {
    let mut w = Window::new("both").await;
    w.add("a.log", &numbered(0, 3));
    w.post("follow", w.follow("a.log", "logs")).await;
    w.until(3).await;
    let first = w.task.take().unwrap();
    w.begin().await;
    w.add("a.log", &numbered(3, 6));
    w.until(6).await;
    let said = w.get("follow").await["follows"][0]["status"]["error"].to_string();
    assert!(said.contains("Another Ryvista"), "{said}");
    first.abort();
    let _ = first.await;
    w.add("a.log", &numbered(6, 9));
    w.until(9).await;
    let said = w.get("follow").await["follows"][0]["status"]["error"].clone();
    assert!(said.as_str().unwrap_or_default().is_empty(), "{said}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_broken_file_of_places_is_told_and_nothing_is_there_twice() {
    let mut w = Window::new("broken").await;
    w.add("a.log", &numbered(0, 3));
    w.post("follow", w.follow("a.log", "logs")).await;
    w.until(3).await;
    w.end().await;
    std::fs::write(w.folder.join("places.json"), "{broken").unwrap();
    w.begin().await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    w.add("a.log", &numbered(3, 4));
    w.until(4).await;
    assert_eq!(w.get("follow").await["follows"][0]["lost"], true);
    assert!(w.folder.join("places.json.broken").is_file());

    // what people saved is there after a start, on whatever port the page is then
    assert_eq!(w.get("state").await["saved"], json!(null));
    let saved = json!([{"name": "Errors", "view": "#db=one&q=level:error"}]);
    assert_eq!(w.post("saved", saved.clone()).await.0, StatusCode::OK);
    assert_eq!(w.post("saved", json!([{"name": "x", "view": "http://a"}])).await.0, 400);
    w.end().await;
    std::fs::write(w.folder.join("alerts.json"), "{broken").unwrap();
    w.begin().await;
    let state = w.get("state").await;
    assert_eq!(state["saved"], saved);
    let lost = state["lost"].to_string();
    assert!(
        lost.contains("alerts.json") && lost.contains("alerts.json.broken"),
        "{lost}"
    );
}

/// So many messages have come to a web address of the database, and no more.
async fn messages(w: &Window, n: usize) -> Vec<Value> {
    let all = || -> Vec<Value> {
        let all = w.db.asked.lock().unwrap();
        let all = all.iter().filter(|a| a.0 == "POST /late");
        all.map(|a| serde_json::from_str(&a.1).unwrap()).collect()
    };
    for _ in 0..200 {
        if all().len() >= n {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(all().len(), n);
    all()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_does_not_ring_again_and_says_when_it_is_over() {
    let mut w = Window::new("restart").await;
    *w.db.count.lock().unwrap() = 9;
    let url = w.get("state").await["own"][0]["url"].as_str().unwrap().to_string();
    let target = json!({"new": {"name": "web", "kind": "web", "url": format!("{url}/late")}});
    assert_eq!(w.post("targets", target).await.0, StatusCode::OK);
    let mut alert = json!({"name": "Many", "on": true, "db": "one", "index": "counted", "time_field": "t",
        "metric": {"op": "count"}, "last_ms": 60_000, "every_ms": 600_000, "above": true, "limit": 5, "send": ["web"]});
    assert_eq!(w.post("alerts", json!({"new": alert})).await.0, StatusCode::OK);
    assert_eq!(messages(&w, 1).await[0]["title"], "Many");
    w.begin().await;
    messages(&w, 1).await;
    let now = &w.get("alerts").await["alerts"][0]["status"];
    assert_eq!(
        (&now["state"], now["log"].as_array().unwrap().len()),
        (&json!("ringing"), 1)
    );
    // the same when the alert was changed in between
    alert["limit"] = json!(6);
    *w.db.count.lock().unwrap() = 1;
    let put = json!({"old": "Many", "new": alert});
    assert_eq!(w.post("alerts", put).await.0, StatusCode::OK);
    assert_eq!(messages(&w, 2).await[1]["title"], "Over: Many");
    w.begin().await;
    messages(&w, 2).await;
}

/// What had not arrived when the program ended goes on to those who do not have it, and to nobody else.
#[tokio::test(flavor = "multi_thread")]
async fn messages_outlive_the_program() {
    let mut w = Window::new("letters").await;
    *w.db.count.lock().unwrap() = 9;
    *w.db.busy.lock().unwrap() = 1000;
    let url = w.get("state").await["own"][0]["url"].as_str().unwrap().to_string();
    for (name, path) in [("late", "late"), ("well", "well")] {
        let target = json!({"new": {"name": name, "kind": "web", "url": format!("{url}/{path}")}});
        assert_eq!(w.post("targets", target).await.0, StatusCode::OK);
    }
    let alert = json!({"name": "Many", "on": true, "db": "one", "index": "counted", "time_field": "t",
        "metric": {"op": "count"}, "last_ms": 60_000, "every_ms": 600_000, "above": true, "limit": 5, "send": ["late", "well"]});
    assert_eq!(w.post("alerts", json!({"new": alert})).await.0, StatusCode::OK);
    messages(&w, 1).await;
    let well = || {
        w.db.asked
            .lock()
            .unwrap()
            .iter()
            .filter(|a| a.0 == "POST /well")
            .count()
    };
    assert_eq!(well(), 1);
    w.end().await;
    *w.db.busy.lock().unwrap() = 0;
    w.begin().await;
    assert_eq!(messages(&w, 2).await[1]["title"], "Many");
    w.begin().await;
    messages(&w, 2).await;
    let well = || {
        w.db.asked
            .lock()
            .unwrap()
            .iter()
            .filter(|a| a.0 == "POST /well")
            .count()
    };
    assert_eq!(well(), 1);

    // an alert that went with its database has nothing to do with a new one of its name, and says nothing any longer
    let gone = json!({"name": "one", "with_all": true});
    assert_eq!(w.post("databases/remove", gone).await.0, StatusCode::OK);
    let one = json!({"name": "one", "url": url, "manage": true});
    assert_eq!(w.post("databases", one).await.0, StatusCode::OK);
    assert_eq!(w.post("alerts", json!({"new": alert})).await.0, StatusCode::OK);
    assert_eq!(messages(&w, 3).await[2]["title"], "Many");
    assert_eq!(
        w.get("alerts").await["alerts"][0]["status"]["log"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

/// One mailbox that is gone keeps the message from nobody else.
#[tokio::test(flavor = "multi_thread")]
async fn each_mailbox_is_told() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let w = Window::new("mail").await;
    *w.db.count.lock().unwrap() = 9;
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = server.local_addr().unwrap().port();
    let taken = Arc::new(Mutex::new(Vec::<String>::new()));
    let all = taken.clone();
    tokio::spawn(async move {
        loop {
            let (stream, _) = server.accept().await.unwrap();
            let all = all.clone();
            tokio::spawn(async move {
                let (read, mut write) = stream.into_split();
                let mut lines = BufReader::new(read).lines();
                let (mut to, mut text) = (String::new(), false);
                write.write_all(b"220 here\r\n").await.unwrap();
                while let Ok(Some(line)) = lines.next_line().await {
                    if text {
                        if line == "." {
                            text = false;
                            all.lock().unwrap().push(to.clone());
                            let _ = write.write_all(b"250 taken\r\n").await;
                        }
                        continue;
                    }
                    let said = if line.starts_with("RCPT") && line.contains("gone@") {
                        "550 no such mailbox"
                    } else if line.starts_with("RCPT") {
                        to = line;
                        "250 ok"
                    } else if line.starts_with("DATA") {
                        text = true;
                        "354 go on"
                    } else {
                        "250 ok"
                    };
                    let _ = write.write_all(format!("{said}\r\n").as_bytes()).await;
                }
            });
        }
    });
    let to = "gone@b.example, ann@b.example, ben@b.example";
    let target = json!({"new": {"name": "mail", "kind": "mail", "server": "127.0.0.1", "port": port, "security": "none",
        "from": "alerts@b.example", "to": to}});
    let (status, said) = w.post("targets/try", target.clone()).await;
    let said = said["error"].as_str().unwrap();
    assert!(
        status == 400 && said.contains("gone@b.example: ") && !said.contains("ann@"),
        "{said}"
    );
    assert_eq!(taken.lock().unwrap().len(), 2);
    assert_eq!(w.post("targets", target).await.0, StatusCode::OK);
    let alert = json!({"name": "Many", "on": true, "db": "one", "index": "counted", "time_field": "t",
        "metric": {"op": "count"}, "last_ms": 60_000, "every_ms": 600_000, "above": true, "limit": 5, "send": ["mail"]});
    assert_eq!(w.post("alerts", json!({"new": alert})).await.0, StatusCode::OK);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(taken.lock().unwrap().len(), 4);
    // the address is corrected, and the message arrives there at once
    let right = json!({"old": "mail", "new": {"name": "mail", "kind": "mail", "server": "127.0.0.1", "port": port, "security": "none",
        "from": "alerts@b.example", "to": to.replace("gone", "new")}});
    assert_eq!(w.post("targets", right).await.0, StatusCode::OK);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let taken = taken.lock().unwrap();
    assert!(taken.len() == 5 && taken[4].contains("new@b.example"), "{taken:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn what_cannot_be_deleted_keeps_no_new_line_away() {
    let w = Window::new("clean").await;
    w.add("a.log", &numbered(0, 3));
    let mut f = w.follow("a.log", "old");
    f["keep_days"] = json!(30);
    w.post("follow", f).await;
    w.until(3).await;
    w.add("a.log", "{\"n\": \"SECRET\"}\n");
    w.until(4).await;
    let said = w.get("follow").await;
    let status = &said["follows"][0]["status"];
    assert!(status["error"].as_str().unwrap().contains("not deleted"), "{said}");
    assert!(
        status["reasons"][0].is_string() && !said.to_string().contains("SECRET"),
        "{said}"
    );
    assert_eq!(said["follows"][0]["size"], said["follows"][0]["files"][0]["size"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_database_that_takes_little_at_once() {
    let w = Window::new("little").await;
    *w.db.most.lock().unwrap() = 5_000;
    let long = format!("{{\"n\": 1, \"t\": \"{}\"}}\n", "x".repeat(6_000));
    w.add("a.log", &(numbered(0, 50) + &long + &numbered(51, 60)));
    w.post("follow", w.follow("a.log", "logs")).await;
    w.until(59).await;
    let f = &w.get("follow").await["follows"][0];
    assert_eq!(
        (&f["written"], &f["failed"], &f["left"]),
        (&json!(59), &json!(1), &json!(0))
    );
    assert!(f["status"]["reasons"][0].as_str().unwrap().contains("at once"));
}

#[tokio::test(flavor = "multi_thread")]
async fn only_what_these_files_wrote_is_too_old() {
    let w = Window::new("old").await;
    let today = jiff::Timestamp::now();
    w.add("a.log", &format!("{today} INFO a\n"));
    let mut f = w.follow("a.log", "there");
    f["keep_days"] = json!(1);
    w.post("follow", f).await;
    let source = w.until(1).await[0]["ryvista"]["source"].as_str().unwrap().to_string();
    assert_eq!(source.len(), 20);
    let asked = w.db.asked.lock().unwrap().clone();
    let body = |path: &str| asked.iter().find(|a| a.0 == path).unwrap().1.clone();
    // an index that is there learns what it does not know
    let learned: Value = serde_json::from_str(&body("PUT /there/_mapping")).unwrap();
    let fields = learned["properties"]["ryvista"]["properties"]
        .as_object()
        .unwrap()
        .clone();
    assert_eq!(fields.keys().collect::<Vec<_>>(), ["file", "source"]);
    let deleted = body("POST /there/_delete_by_query");
    for part in [&source, "ryvista.source.keyword", "now-1d"] {
        assert!(deleted.contains(part), "{deleted}");
    }
    // and the same question is asked before someone decides
    let older = json!({"db": "one", "path": w.log("a.log"), "index": "there", "days": 1});
    assert_eq!(w.post("follow/older", older).await.1, json!({"count": 7}));
    let counted = w.db.asked.lock().unwrap().last().unwrap().clone();
    assert_eq!(counted, ("POST /there/_count".into(), deleted));
}

/// Who guesses waits longer and longer. Who knows the password gets in all the same, and the count begins anew.
#[tokio::test]
async fn passwords_are_not_guessed_quickly() {
    let db = Database {
        users: true,
        ..Default::default()
    };
    let (url, c) = start(&db, &[]).await.unwrap();
    let to = format!("{url}/api/login");
    let login = |user: &str, password: &str| json!({"db": "db", "user": user, "password": password});
    let wrong = login("reader", "x");
    let tries = async || {
        let tries = futures_util::future::join_all((0..4).map(|_| ask(&c, &to, "", wrong.clone())));
        assert!(tries.await.iter().all(|t| t.0 == StatusCode::FORBIDDEN));
    };
    tries().await;
    assert_eq!(ask(&c, &to, "", login("reader", "secret")).await.0, StatusCode::OK);
    let began = std::time::Instant::now();
    assert_eq!(ask(&c, &to, "", login("reader", "secret")).await.0, StatusCode::OK);
    assert!(began.elapsed() < Duration::from_millis(500));
    tries().await;
    let began = std::time::Instant::now();
    let many = futures_util::future::join_all((0..60).map(|_| ask(&c, &to, "", wrong.clone())));
    // another name is not held up
    let other = async {
        ask(&c, &to, "", login("other", "x")).await;
        began.elapsed()
    };
    let (many, other) = tokio::join!(many, other);
    let refused = many.iter().filter(|t| t.0 == StatusCode::TOO_MANY_REQUESTS).count();
    assert!(refused >= 30, "{refused}");
    assert!(other < Duration::from_secs(1), "{other:?}");
    // (a second after the last wrong one, and the half a second every refusal takes)
    assert!(began.elapsed() > Duration::from_millis(800));
}

/// While others try one password after another with someone's name, the browser of this person gets in.
#[tokio::test(flavor = "multi_thread")]
async fn guessing_keeps_nobody_out() {
    let db = Database {
        users: true,
        ..Default::default()
    };
    let (url, c) = start(&db, &[]).await.unwrap();
    let to = format!("{url}/api/login");
    let sign_in = json!({"db": "db", "user": "reader", "password": "secret"});
    let r = c
        .post(&to)
        .header("x-ryvista", "1")
        .json(&sign_in)
        .send()
        .await
        .unwrap();
    let all: Vec<&str> = (r.headers().get_all("set-cookie").iter())
        .map(|c| c.to_str().unwrap())
        .collect();
    assert!(all.len() == 2 && all[1].contains("-known=") && all[1].contains("HttpOnly") && all[1].contains("Max-Age"));
    let known = all[1].split(';').next().unwrap().to_string();
    assert!(!known.contains("reader"));
    let wrong = json!({"db": "db", "user": "reader", "password": "x"});
    let guesses: Vec<_> = (0..40)
        .map(|_| {
            let (c, to, wrong) = (c.clone(), to.clone(), wrong.clone());
            tokio::spawn(async move {
                loop {
                    ask(&c, &to, "", wrong.clone()).await;
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
        })
        .collect();
    tokio::time::sleep(Duration::from_secs(2)).await;
    let began = std::time::Instant::now();
    assert_eq!(ask(&c, &to, &known, sign_in.clone()).await.0, StatusCode::OK);
    assert!(began.elapsed() < Duration::from_secs(1));
    // (a mark that nobody gave out is worth nothing, and one of another name neither)
    let (name, _) = known.split_once('=').unwrap();
    let planted = format!("{name}={}", "a".repeat(32));
    assert_eq!(ask(&c, &to, &planted, sign_in).await.0, StatusCode::TOO_MANY_REQUESTS);
    guesses.iter().for_each(|g| g.abort());
}

/// A database that does not answer has places of its own, for signing in and for formulas.
#[tokio::test(flavor = "multi_thread")]
async fn a_slow_database_holds_up_no_other() {
    let slow = Database {
        users: true,
        hangs: true,
        ..Default::default()
    };
    let upstream = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let other = format!("slow=http://{}", upstream.local_addr().unwrap());
    let router = Router::new().fallback(database).with_state(slow);
    tokio::spawn(async move { axum::serve(upstream, router).await });
    let db = Database {
        users: true,
        ..Default::default()
    };
    let (url, c) = start(&db, &[&other]).await.unwrap();
    let to = format!("{url}/api/login");
    let sign_in = |db: &str| json!({"db": db, "user": "reader", "password": "secret"});
    let post = |to: String, body: Value| {
        let c = c.clone();
        tokio::spawn(async move { ask(&c, &to, "", body).await })
    };
    let waiting: Vec<_> = (0..6).map(|_| post(to.clone(), sign_in("slow"))).collect();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let soon = Duration::from_secs(2);
    let said = tokio::time::timeout(soon, ask(&c, &to, "", sign_in("db")))
        .await
        .unwrap();
    assert_eq!(said.0, StatusCode::OK);
    waiting.iter().for_each(|w| w.abort());

    let (url, c) = start(&Database::default(), &[]).await.unwrap();
    let to = format!("{url}/api/db/db/chart");
    let chart = |index: &str| {
        json!({"scope": {"index": index, "time": {"field": "t", "from": 0, "to": 1000}},
            "metric": {"op": "formula", "field": "count() * 2"}})
    };
    let waiting: Vec<_> = (0..3).map(|_| post(to.clone(), chart("silent"))).collect();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (status, said) = tokio::time::timeout(soon, ask(&c, &to, "", chart("a"))).await.unwrap();
    assert_eq!(status, StatusCode::OK, "{said}");
    waiting.iter().for_each(|w| w.abort());
}

/// What was saved goes with the database when that gets another name, and there is room for very much of it.
#[tokio::test(flavor = "multi_thread")]
async fn what_was_saved_follows_the_name() {
    let mut w = Window::new("views").await;
    let long = |n: usize| json!({"name": format!("{n}"), "view": format!("#index=a&db=one&q={}", "x".repeat(9_000))});
    let mut all: Vec<Value> = (0..80).map(long).collect();
    all.push(json!({"name": "other", "view": "#db=else&q=db%3Done"}));
    all.push(json!({"name": "first", "view": "#q=db=one"}));
    assert_eq!(w.post("saved", json!(all)).await.0, StatusCode::OK);
    let alert = json!({"name": "a", "on": true, "db": "one", "index": "counted", "time_field": "t", "view": "#db=one&q=x",
        "metric": {"op": "count"}, "last_ms": 60_000, "every_ms": 600_000, "above": true, "limit": 5, "send": []});
    assert_eq!(w.post("alerts", json!({"new": alert})).await.0, StatusCode::OK);
    let url = w.get("state").await["own"][0]["url"].clone();
    let two = json!({"old": "one", "name": "two & more", "url": url, "manage": true});
    assert_eq!(w.post("databases", two).await.0, StatusCode::OK);
    w.begin().await;
    let saved = w.get("state").await["saved"].as_array().unwrap().clone();
    assert_eq!(saved.len(), 82);
    let view = |n: usize| saved[n]["view"].as_str().unwrap();
    assert!(
        view(0).starts_with("#index=a&db=two+%26+more&q=xxx"),
        "{}",
        &view(0)[..60]
    );
    assert_eq!((view(80), view(81)), ("#db=else&q=db%3Done", "#q=db=one"));
    let of_alert = &w.get("alerts").await["alerts"][0]["alert"];
    assert_eq!(
        (&of_alert["db"], &of_alert["view"]),
        (&json!("two & more"), &json!("#db=two+%26+more&q=x"))
    );
}

#[tokio::test]
async fn one_panel_does_not_ask_for_millions_of_numbers() {
    let (url, c) = start(&Database::default(), &[]).await.unwrap();
    let chart = |bars: i64, size: usize| {
        let scope = json!({"index": "a", "time": {"field": "t", "from": 0, "to": bars * 1000}});
        json!({"scope": scope, "over": {"interval_ms": 1000, "time_zone": "UTC"}, "split": {"field": "a", "size": size},
            "metric": {"op": "avg", "field": "n"}, "more": [{"op": "max", "field": "n"}]})
    };
    let to = format!("{url}/api/db/db/chart");
    assert_eq!(ask(&c, &to, "", chart(500, 50)).await.0, StatusCode::OK);
    let (status, said) = ask(&c, &to, "", chart(900, 50)).await;
    assert!(
        status == 400 && said["error"].as_str().unwrap().contains("too many numbers"),
        "{said}"
    );
}
