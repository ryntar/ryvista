//! What the program is told: flags and the config file.
use std::{collections::HashSet, fs, net::SocketAddr, path::PathBuf};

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
  --open-to-all       serve databases that need no password to everyone who reaches the address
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ca_cert: Option<PathBuf>,
    /// Everyone who opens the page reads with this user. Without it people sign in themselves.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub password_file: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_key_file: Option<PathBuf>,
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
}

pub enum Args {
    Run(Config),
    Print(String),
}

pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Args, String> {
    let mut args = args.into_iter();
    let (mut file, mut listen, mut url, mut ca) = (File::default(), None, None, None);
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
            "--open-to-all" => open_to_all = true,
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
    if given.is_empty() && databases.is_empty() {
        given.push("http://localhost:9200".into());
    }
    for text in given {
        let (name, address) = match text.split_once('=') {
            Some((n, a)) if !n.contains("://") => (n.to_string(), a.to_string()),
            _ => (
                text.split_once("://")
                    .map_or(text.as_str(), |x| x.1)
                    .trim_end_matches('/')
                    .to_string(),
                text,
            ),
        };
        let (user, password_file, api_key_file) = (None, None, None);
        databases.push(Database {
            name,
            url: address,
            ca_cert: ca.clone(),
            user,
            password_file,
            api_key_file,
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
    let url = url.or(file.url).map(|u| u.trim_end_matches('/').to_string());
    if let Some(u) = &url {
        let parsed = reqwest::Url::parse(u).map_err(|e| format!("--url {u}: {e}"))?;
        if !matches!(parsed.scheme(), "http" | "https") || parsed.path() != "/" {
            return Err(format!(
                "--url {u}: write it as https://logs.example.com, without a path"
            ));
        }
    }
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
    Ok(Args::Run(Config {
        console: console && !file.no_console,
        links: file.link,
        listen,
        url,
        open_to_all: open_to_all || file.open_to_all,
        browser,
        databases,
    }))
}

pub(crate) fn check(d: &mut Database) -> Result<(), String> {
    let name = &d.name;
    if name.is_empty() || name.len() > 100 || name.contains(char::is_control) {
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
    d.url = url.as_str().trim_end_matches('/').to_string();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_of_the_config_file() {
        let file = |text: &str| {
            let path = std::env::temp_dir().join(format!("ryvista-{}.toml", std::process::id()));
            fs::write(&path, text).unwrap();
            let r = parse(["--config".to_string(), path.display().to_string()]);
            fs::remove_file(path).unwrap();
            match r {
                Ok(Args::Run(c)) => Ok(c),
                Ok(_) => unreachable!(),
                Err(e) => Err(e),
            }
        };
        let c = file("no_console = true\n[[link]]\nname = 'Errors'\nview = 'https://a.b/#db=x&q=y#z'").unwrap();
        assert!(!c.console);
        assert_eq!(c.links[0].view, "#db=x&q=y#z");
        assert!(file("[[link]]\nname = 'a'\nview = 'javascript:alert(1)'").is_err());
        assert!(file("[[link]]\nname = ' '\nview = '#a'").is_err());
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
    fn refused() {
        for (args, part) in [
            (&["http://u:p@a:1"][..], "password"),
            (&["ftp://a"], "http://host"),
            (&["x=http://a", "x=http://b"], "two databases"),
            (&["--listen"], "needs a value"),
            (&["--no-browser=1"], "takes no value"),
            (&["--nonsense"], "unknown option"),
            (&["--url", "https://a/b"], "without a path"),
            (&["--listen", "here"], "no address"),
        ] {
            let e = run(args).unwrap_err();
            assert!(e.contains(part), "{args:?}: {e}");
        }
    }
}
