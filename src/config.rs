//! What the program is told: flags and the config file.
use std::{collections::HashSet, fs, net::SocketAddr, path::PathBuf};

use crate::{alerts::Alert, follow::Follow, query::Metric, send::Target, ssh};
use serde::{Deserialize, Serialize};

pub const USAGE: &str = "\
ryvista: a light view into Elasticsearch and Ryntar

Usage: ryvista [OPTIONS] [DATABASE...]

DATABASE is the address of a database, http://localhost:9200 when none is given.
Give it a name with NAME=ADDRESS: ryvista shop=https://10.0.0.5:9200

Options:
  --config FILE       read databases and settings from a file (see the README)
  --listen ADDRESS    where the page is served [127.0.0.1:5602]
  --url URL           the address people open when there is a proxy in front
  --ca-cert FILE      trust this certificate authority (PEM) for the databases given here
  --ssh SERVER        reach the databases given here through this server, as ssh does: user@server
  --open-to-all       serve databases that need no password to everyone who reaches the address
  --manage            let people change indices, backups and users of the database, as far as their account may
  --no-console        leave out the page where people write requests themselves
  --no-browser        do not open the browser
  -h, --help          show this
  -V, --version       show the version";

#[derive(Debug, Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct File {
    listen: Option<String>,
    url: Option<String>,
    #[serde(default)]
    open_to_all: bool,
    #[serde(default)]
    database: Vec<Database>,
    #[serde(default)]
    no_console: bool,
    #[serde(default)]
    link: Vec<Link>,
    #[serde(default)]
    alert: Vec<Watch>,
    #[serde(default)]
    send: Vec<toml::Table>,
    #[serde(default)]
    follow: Vec<Log>,
    state: Option<PathBuf>,
}

/// A log that is followed, as it is written in the file.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Log {
    database: String,
    path: String,
    index: String,
    /// What was in the files before is left out.
    #[serde(default)]
    only_new: bool,
    /// Older documents are deleted.
    keep: Option<String>,
}

impl Log {
    fn follow(self) -> Result<Follow, String> {
        const DAY: i64 = 86_400_000;
        let keep = self.keep.as_deref().map(milliseconds).transpose()?;
        if keep.is_some_and(|ms| ms < DAY || ms % DAY != 0) {
            return Err("keep is for whole days, write 30d".into());
        }
        let f = Follow {
            on: true,
            db: self.database,
            path: self.path,
            index: self.index,
            from_start: !self.only_new,
            keep_days: keep.map(|ms| u32::try_from(ms / DAY).unwrap_or(u32::MAX)),
        };
        f.check()?;
        Ok(f)
    }
}

/// An alert as it is written in the file.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Watch {
    name: String,
    database: String,
    index: String,
    #[serde(default)]
    query: String,
    #[serde(default = "timestamp")]
    time_field: String,
    /// Of the times in the query, as Europe/Berlin. Without it they are UTC.
    #[serde(default)]
    time_zone: String,
    #[serde(default = "count")]
    measure: String,
    #[serde(default)]
    field: String,
    /// Each value of this field is measured for itself.
    by: Option<String>,
    more_than: Option<f64>,
    less_than: Option<f64>,
    last: String,
    #[serde(default = "minute")]
    every: String,
    #[serde(default)]
    send: Vec<String>,
    #[serde(default)]
    view: String,
}

fn timestamp() -> String {
    "@timestamp".into()
}

fn count() -> String {
    "count".into()
}

fn minute() -> String {
    "1m".into()
}

impl Watch {
    fn alert(self) -> Result<Alert, String> {
        let field = self.field;
        let metric = match self.measure.as_str() {
            "count" if field.is_empty() => Metric::Count {},
            m if field.is_empty() && m.contains('(') => Metric::Formula { field: m.into() },
            _ if field.is_empty() => return Err("it needs the field that is measured".into()),
            "avg" => Metric::Avg { field },
            "sum" => Metric::Sum { field },
            "min" => Metric::Min { field },
            "max" => Metric::Max { field },
            "unique" => Metric::Unique { field },
            m => match m.strip_prefix('p').and_then(|p| p.parse().ok()) {
                Some(percent) => Metric::Percentile { field, percent },
                None => return Err(format!("measure {m:?}: count, avg, sum, min, max, unique or p95")),
            },
        };
        let (above, limit) = match (self.more_than, self.less_than) {
            (Some(n), None) => (true, n),
            (None, Some(n)) => (false, n),
            _ => return Err("it needs either more_than or less_than".into()),
        };
        let alert = Alert {
            name: self.name,
            on: true,
            db: self.database,
            index: self.index,
            query: self.query,
            filters: Vec::new(),
            computed: Vec::new(),
            time_field: self.time_field,
            nanos: false,
            zone: self.time_zone,
            metric,
            by: self.by,
            above,
            limit,
            last_ms: milliseconds(&self.last)?,
            every_ms: milliseconds(&self.every)?,
            send: self.send,
            view: match self.view.split_once('#') {
                Some((_, v)) => format!("#{v}"),
                None if self.view.trim().is_empty() => String::new(),
                None => return Err("view: copy the whole address of the page, with its # part".into()),
            },
        };
        alert.check()?;
        Ok(alert)
    }
}

fn milliseconds(text: &str) -> Result<i64, String> {
    let units = [
        ("ms", 1),
        ("s", 1_000),
        ("m", 60_000),
        ("h", 3_600_000),
        ("d", 86_400_000),
    ];
    let found = units.iter().find_map(|(u, ms)| {
        let n: i64 = text.strip_suffix(u)?.parse().ok()?;
        n.checked_mul(*ms)
    });
    found.ok_or(format!("{text:?} is no time, write 30s, 5m, 1h or 1d"))
}

/// A target as it is written in the file. Its secrets are in files of their own.
fn target(mut table: toml::Table) -> Result<Target, String> {
    for secret in ["token", "password", "url"] {
        if secret != "url" && table.contains_key(secret) {
            return Err(format!(
                "write {secret}_file, the path of a file with the {secret} in it"
            ));
        }
        if let Some(path) = table.remove(&format!("{secret}_file")) {
            let path = path.as_str().ok_or(format!("{secret}_file is no path"))?;
            let text = fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
            // (a password may have spaces at its ends, and an editor leaves only the end of the line)
            let text = match secret {
                "password" => text.trim_end_matches(['\r', '\n']),
                _ => text.trim(),
            };
            table.insert(secret.into(), text.into());
        }
    }
    let given = serde_json::to_value(&table).map_err(|e| e.to_string())?;
    let target: Target = serde_json::from_value(given).map_err(|e| e.to_string())?;
    let known = serde_json::to_value(&target).expect("plain data");
    if let Some(key) = table.keys().find(|k| known.get(k).is_none()) {
        return Err(format!("there is no {key:?} in it"));
    }
    target.check()?;
    Ok(target)
}

/// A search or a dashboard everyone finds on the first page.
#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Link {
    pub name: String,
    /// What stands in the address of the page, from the # on.
    pub view: String,
}

#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Database {
    pub name: String,
    pub url: String,
    /// It is reached through this server, and the address is as the server sees it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ssh: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ca_cert: Option<PathBuf>,
    /// Everyone who opens the page reads with this user. Without it people sign in themselves.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub password_file: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_key_file: Option<PathBuf>,
    /// Indices, backups and users can be changed in the page, as far as the account there may.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub manage: bool,
}

#[derive(Debug)]
pub struct Config {
    pub listen: SocketAddr,
    pub url: Option<String>,
    pub open_to_all: bool,
    pub browser: bool,
    pub databases: Vec<Database>,
    pub console: bool,
    pub links: Vec<Link>,
    pub alerts: Vec<Alert>,
    pub targets: Vec<Target>,
    pub follows: Vec<Follow>,
    /// Where it is written down how far the files were read.
    pub state: Option<PathBuf>,
}

pub enum Args {
    Run(Config),
    Print(String),
}

pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Args, String> {
    let mut args = args.into_iter();
    let (mut file, mut listen, mut url, mut ca) = (File::default(), None, None, None);
    let (mut manage, mut ssh) = (false, None);
    let (mut open_to_all, mut browser, mut console, mut given) = (false, true, true, Vec::new());
    while let Some(arg) = args.next() {
        let (flag, mut inline) = match arg.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f.to_string(), Some(v.to_string())),
            _ => (arg.clone(), None),
        };
        let mut value = || {
            inline
                .take()
                .or_else(|| args.next())
                .ok_or(format!("{flag} needs a value"))
        };
        match flag.as_str() {
            "-h" | "--help" => return Ok(Args::Print(USAGE.into())),
            "-V" | "--version" => return Ok(Args::Print(format!("ryvista {}", env!("CARGO_PKG_VERSION")))),
            "--config" => {
                let path = value()?;
                let text = fs::read_to_string(&path).map_err(|e| format!("{path}: {e}"))?;
                file = toml::from_str(&text).map_err(|e| format!("{path}: {e}"))?;
            }
            "--listen" => listen = Some(value()?),
            "--url" => url = Some(value()?),
            "--ca-cert" => ca = Some(PathBuf::from(value()?)),
            "--ssh" => ssh = Some(value()?),
            "--open-to-all" => open_to_all = true,
            "--manage" => manage = true,
            "--no-console" => console = false,
            "--no-browser" => browser = false,
            f if f.starts_with('-') => return Err(format!("unknown option {f}, see --help")),
            _ => given.push(arg),
        }
        if inline.is_some() {
            return Err(format!("{flag} takes no value"));
        }
    }
    let mut databases = file.database;
    if given.is_empty() && !databases.is_empty() {
        // (said, and not left out in silence: someone counts on it)
        let flags = [
            (manage, "--manage", "manage = true"),
            (ca.is_some(), "--ca-cert", "ca_cert"),
            (ssh.is_some(), "--ssh", "ssh"),
        ];
        if let Some((_, flag, key)) = flags.into_iter().find(|f| f.0) {
            return Err(format!(
                "{flag} is for databases given on the command line. For those of the config file write {key} in their [[database]]"
            ));
        }
    }
    if given.is_empty() && databases.is_empty() {
        given.push("http://localhost:9200".into());
    }
    for text in given {
        let (name, address) = match text.split_once('=') {
            Some((n, a)) if !n.contains("://") => (n.to_string(), a.to_string()),
            _ => {
                let name = text.split_once("://").map_or(text.as_str(), |x| x.1);
                // (a password in it would be refused, and must not be in what is said about that)
                let name = name.rsplit_once('@').map_or(name, |x| x.1);
                (name.trim_end_matches('/').to_string(), text)
            }
        };
        let (user, password_file, api_key_file) = (None, None, None);
        databases.push(Database {
            name,
            url: address,
            ssh: ssh.clone(),
            ca_cert: ca.clone(),
            user,
            password_file,
            api_key_file,
            manage,
        });
    }
    let mut names = HashSet::new();
    for d in &mut databases {
        check(d)?;
        if !names.insert(d.name.clone()) {
            return Err(format!("two databases have the name {:?}", d.name));
        }
    }
    let listen = listen.or(file.listen).unwrap_or("127.0.0.1:5602".into());
    let listen = listen
        .parse()
        .map_err(|_| format!("{listen:?} is no address to listen on, write 127.0.0.1:5602"))?;
    let url = url.or(file.url).map(|u| origin(&u)).transpose()?;
    for l in &mut file.link {
        // (the whole address may be copied from the browser)
        match l.view.split_once('#') {
            Some((_, view)) if !l.name.trim().is_empty() => l.view = format!("#{view}"),
            _ => {
                return Err(format!(
                    "link {:?}: it needs a name, and the address of a view with its # part",
                    l.name
                ));
            }
        }
    }
    let mut targets = Vec::new();
    for t in file.send {
        let name = t
            .get("name")
            .and_then(|n| n.as_str())
            .unwrap_or("without a name")
            .to_string();
        if targets.iter().any(|t: &Target| t.name == name) {
            return Err(format!("send {name}: there are two with this name"));
        }
        targets.push(target(t).map_err(|e| format!("send {name}: {e}"))?);
    }
    let mut alerts: Vec<Alert> = Vec::new();
    for w in file.alert {
        let name = w.name.clone();
        let wrong = |e: String| format!("alert {name:?}: {e}");
        let a = w.alert().map_err(wrong)?;
        if !names.contains(&a.db) {
            return Err(wrong(format!("there is no database {:?}", a.db)));
        }
        if let Some(to) = a.send.iter().find(|s| !targets.iter().any(|t: &Target| t.name == **s)) {
            return Err(wrong(format!("there is no [[send]] with the name {to:?}")));
        }
        if alerts.iter().any(|x| x.name == a.name) {
            return Err(wrong("there are two with this name".into()));
        }
        alerts.push(a);
    }
    let mut follows: Vec<Follow> = Vec::new();
    for l in file.follow {
        let path = l.path.clone();
        let wrong = |e: String| format!("follow {path:?}: {e}");
        let f = l.follow().map_err(wrong)?;
        if !names.contains(&f.db) {
            return Err(wrong(format!("there is no database {:?}", f.db)));
        }
        if follows.iter().any(|x| x.key() == f.key()) {
            return Err(wrong("it is there twice".into()));
        }
        follows.push(f);
    }
    if !follows.is_empty() && file.state.is_none() {
        return Err(
            "to follow files, write state = \"a file\" at the top: Ryvista keeps there how far it has read".into(),
        );
    }
    if file
        .state
        .as_ref()
        .is_some_and(|s| s.extension().is_some_and(|e| e == "alerts"))
    {
        return Err(
            "state: take a name that does not end in .alerts, as what the alerts have told is kept there".into(),
        );
    }
    Ok(Args::Run(Config {
        follows,
        state: file.state,
        alerts,
        targets,
        console: console && !file.no_console,
        links: file.link,
        listen,
        url,
        open_to_all: open_to_all || file.open_to_all,
        browser,
        databases,
    }))
}

/// The address people open, as scheme, host and port and nothing else: links in messages are made with it.
fn origin(text: &str) -> Result<String, String> {
    let u = reqwest::Url::parse(text).map_err(|e| format!("--url: {e}, write it as https://logs.example.com"))?;
    let user = !u.username().is_empty() || u.password().is_some();
    if user || u.path() != "/" || u.query().is_some() || u.fragment().is_some() {
        // (not repeated: there may be a password in it)
        return Err("--url: write it as https://logs.example.com, without a path, a user or anything behind it".into());
    }
    match u.scheme() {
        "http" | "https" => Ok(u.origin().ascii_serialization()),
        _ => Err(format!("--url {text}: write it as https://logs.example.com")),
    }
}

pub(crate) fn check(d: &mut Database) -> Result<(), String> {
    let name = &d.name;
    if name.is_empty() || name.chars().count() > 100 || name.contains(char::is_control) {
        return Err(format!("{name:?} cannot be the name of a database"));
    }
    let url = reqwest::Url::parse(&d.url).map_err(|e| format!("address of {name}: {e}"))?;
    if !matches!(url.scheme(), "http" | "https") || url.query().is_some() || url.fragment().is_some() {
        return Err(format!("address of {name}: write it as http://host:9200"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(format!(
            "address of {name}: leave the password out, others can see it in the list of processes. \
             Sign in on the page, or set user and password_file in the config file"
        ));
    }
    if d.user.is_some() != d.password_file.is_some() || (d.user.is_some() && d.api_key_file.is_some()) {
        return Err(format!("{name}: set user with password_file, or api_key_file alone"));
    }
    if let Some(s) = &mut d.ssh {
        ssh::Server::read(s).map_err(|e| format!("{name}: {e}"))?;
        *s = s.trim().into();
    }
    d.url = url.as_str().trim_end_matches('/').to_string();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_that_are_followed() {
        let root = if cfg!(windows) { "C:/x/" } else { "/x/" };
        let log = &format!("[[follow]]\ndatabase = 'a'\npath = '{root}*.log'\nindex = 'logs-x'\n");
        let all = |more: &str| {
            file(&format!(
                "state = '/x/s'\n[[database]]\nname = 'a'\nurl = 'http://a:1'\n{log}{more}"
            ))
        };
        let f = all("keep = '30d'").unwrap().follows.remove(0);
        assert_eq!((f.on, f.from_start, f.keep_days), (true, true, Some(30)));
        assert!(!all("only_new = true").unwrap().follows[0].from_start);
        for (wrong, why) in [
            ("keep = '36h'", "whole days"),
            ("only = true", "unknown field"),
            (log, "twice"),
            (&log.replace("'a'", "'b'"), "no database"),
            (&log.replace("/x/", "x/"), "whole path"),
            (&log.replace("logs-x", "Logs"), "small letters"),
        ] {
            let e = all(wrong).unwrap_err();
            assert!(e.contains(why), "{wrong}: {e}");
        }
        let e = file(&format!("[[database]]\nname = 'a'\nurl = 'http://a:1'\n{log}")).unwrap_err();
        assert!(e.contains("state ="), "{e}");
    }

    #[test]
    fn links_of_the_config_file() {
        let c = file("no_console = true\n[[link]]\nname = 'Errors'\nview = 'https://a.b/#db=x&q=y#z'").unwrap();
        assert!(!c.console);
        assert_eq!(c.links[0].view, "#db=x&q=y#z");
        assert!(file("[[link]]\nname = 'a'\nview = 'javascript:alert(1)'").is_err());
        assert!(file("[[link]]\nname = ' '\nview = '#a'").is_err());
    }

    #[test]
    fn alerts_of_the_file() {
        let secret = std::env::temp_dir().join(format!("ryvista-token-{}", std::process::id()));
        fs::write(&secret, "12:ab\n").unwrap();
        let team = format!(
            "[[send]]\nname = 'team'\nkind = 'telegram'\nchat = '-5'\ntoken_file = '{}'\n",
            secret.display()
        );
        let db = "[[database]]\nname = 'logs'\nurl = 'http://h:9200'\n";
        let errors = "[[alert]]\nname = 'Errors'\ndatabase = 'logs'\nindex = 'logs-*'\nquery = 'level:error'\nlast = '5m'\nsend = ['team']\n";
        let c = file(&format!("{db}{team}{errors}more_than = 100")).unwrap();
        assert_eq!(
            (c.alerts[0].last_ms, c.alerts[0].every_ms, c.alerts[0].above),
            (300_000, 60_000, true)
        );
        assert_eq!(c.alerts[0].metric, Metric::Count {});
        assert!(matches!(&c.targets[0].way, crate::send::Way::Telegram { token, .. } if token == "12:ab"));
        let more = "more_than = 5\nby = 'service'\nmeasure = 'count(level: error) / count() * 100'";
        let c = file(&format!("{db}{team}{errors}{more}")).unwrap();
        assert_eq!(c.alerts[0].by.as_deref(), Some("service"));
        assert!(matches!(&c.alerts[0].metric, Metric::Formula { .. }));
        for bad in [
            format!("{db}{team}{errors}more_than = 1\nmeasure = 'count( / 2'"),
            format!("{db}{team}{errors}"),
            format!("{db}{team}{errors}more_than = 1\nless_than = 2"),
            format!("{db}{team}{errors}more_than = 1\nmeasure = 'p95'"),
            format!("{db}{errors}more_than = 1"),
            format!("{team}{errors}more_than = 1"),
            format!("{db}[[send]]\nname = 'x'\nkind = 'telegram'\nchat = '1'\ntoken = '1:a'"),
            format!("{db}{}chanel = 'x'\n{errors}more_than = 1", team),
            format!("{db}{team}{team}{errors}more_than = 1"),
            format!("{db}{team}{errors}more_than = 1\nview = 'https://logs.example/'"),
        ] {
            assert!(file(&bad).is_err(), "{bad}");
        }
        let _ = fs::remove_file(secret);
    }

    /// (each test has a file of its own: they run at the same time)
    fn file(text: &str) -> Result<Config, String> {
        let path = std::env::temp_dir().join(format!("ryvista-{}.toml", crate::random()));
        fs::write(&path, text).unwrap();
        let r = run(&["--config", path.to_str().unwrap()]);
        fs::remove_file(path).unwrap();
        r
    }

    fn run(args: &[&str]) -> Result<Config, String> {
        match parse(args.iter().map(|s| s.to_string()))? {
            Args::Run(c) => Ok(c),
            Args::Print(t) => Err(t),
        }
    }

    #[test]
    fn local_by_default() {
        let c = run(&[]).unwrap();
        assert!(c.listen.ip().is_loopback() && !c.open_to_all && c.browser);
        assert_eq!(c.databases[0].url, "http://localhost:9200");
        assert_eq!(c.databases[0].name, "localhost:9200");
    }

    #[test]
    fn names_and_flags() {
        let c = run(&[
            "shop=https://a:1/",
            "http://b:2/es/",
            "--listen=0.0.0.0:80",
            "--ca-cert",
            "x.pem",
        ])
        .unwrap();
        assert_eq!(
            (c.databases[0].name.as_str(), c.databases[0].url.as_str()),
            ("shop", "https://a:1")
        );
        assert_eq!(
            (c.databases[1].name.as_str(), c.databases[1].url.as_str()),
            ("b:2/es", "http://b:2/es")
        );
    }

    #[test]
    fn flags_that_would_do_nothing_are_told() {
        let c = std::env::temp_dir().join(format!("ryvista-flags-{}.toml", std::process::id()));
        fs::write(&c, "[[database]]\nname = 'a'\nurl = 'http://a:1'\n").unwrap();
        let c = c.to_str().unwrap();
        for more in [&["--manage"][..], &["--ca-cert", "/x"], &["--ssh", "u@h"]] {
            let e = run(&[&["--config", c], more].concat()).unwrap_err();
            assert!(e.contains(more[0]) && e.contains("[[database]]"), "{e}");
        }
        let both = run(&["--config", c, "--manage", "b=http://b:1"]).unwrap();
        let manage: Vec<_> = both.databases.iter().map(|d| (d.name.as_str(), d.manage)).collect();
        assert_eq!(manage, [("a", false), ("b", true)]);
        fs::remove_file(c).unwrap();
    }

    #[test]
    fn the_address_people_open() {
        for (given, kept) in [
            ("https://Logs.example/", "https://logs.example"),
            ("https://a:443", "https://a"),
            ("http://a:81/", "http://a:81"),
        ] {
            assert_eq!(run(&["--url", given]).unwrap().url.as_deref(), Some(kept));
        }
        let long = format!("{}=http://a", "б".repeat(100));
        assert!(run(&[&long]).is_ok() && run(&[&format!("б{long}")]).is_err());
    }

    #[test]
    fn refused() {
        for (args, part) in [
            (&["http://u:p@a:1"][..], "password"),
            (&["ftp://a"], "http://host"),
            (&["x=http://a", "x=http://b"], "two databases"),
            (&["--listen"], "needs a value"),
            (&["--no-browser=1"], "takes no value"),
            (&["--nonsense"], "unknown option"),
            (&["--url", "https://a/b"], "without a path"),
            (&["--url", "https://a/?b"], "without a path"),
            (&["--url", "https://a/#b"], "without a path"),
            (&["--url", "https://u:p@a"], "a user"),
            (&["--url", "ftp://a/"], "https://"),
            (&["--listen", "here"], "no address"),
            (&["--ssh=-oProxyCommand=x", "http://a"], "no server for ssh"),
        ] {
            let e = run(args).unwrap_err();
            assert!(e.contains(part), "{args:?}: {e}");
        }
    }

    #[test]
    fn no_password_is_repeated() {
        for args in [
            &["--url", "https://ann:geheim@h:99999"][..],
            &["--url", "ftp://ann:geheim@h"],
            &["http://ann:geheim@h:9200"],
            &["http://ann:geheim@h:99999"],
            &["http://ann:ge@heim@h:9200"],
            &["--ssh", "ann:geheim@h", "http://a"],
        ] {
            let e = run(args).unwrap_err();
            assert!(!e.contains("heim"), "{e}");
        }
    }

    #[test]
    fn a_password_keeps_its_spaces() {
        let secret = std::env::temp_dir().join(format!("ryvista-mail-{}", std::process::id()));
        fs::write(&secret, " pa ss \r\n").unwrap();
        let mail = format!(
            "[[send]]\nname = 'm'\nkind = 'mail'\nserver = 's'\nport = 25\nsecurity = 'tls'\nuser = 'u'\n\
             from = 'a@b.c'\nto = 'a@b.c'\npassword_file = '{}'\n",
            secret.display()
        );
        let c = file(&mail).unwrap();
        fs::remove_file(secret).unwrap();
        assert!(matches!(&c.targets[0].way, crate::send::Way::Mail { password, .. } if password == " pa ss "));
    }
}
