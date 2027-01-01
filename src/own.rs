//! The databases of the desktop program: people add them in the window, and they are kept in a file.
//! It has addresses only, never a password.
use std::{
    fs::{self, File},
    io::{self, ErrorKind},
    path::PathBuf,
    sync::Mutex,
};

use serde::{Deserialize, Serialize};

use crate::{
    config::{self, Database, Link},
    keep,
    updates::Updates,
};

/// The file with the saved searches, beside the one with the databases.
const VIEWS: &str = "views.json";

#[derive(Serialize, Deserialize, Default, Clone)]
struct Kept {
    /// Where the page is served. The browser inside keeps how someone likes the page under the address, so it stays the same.
    port: u16,
    #[serde(default)]
    databases: Vec<Database>,
    /// New versions are not looked for.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    no_updates: bool,
}

/// The address of a view that leads to the database `old`, leading to `new`. None: it does not. Nothing else in it changes.
pub fn led_to(view: &str, old: &str, new: &str) -> Option<String> {
    let of = |part: &str| {
        let u = reqwest::Url::parse(&format!("http://x/?{part}")).ok()?;
        let (name, value) = u.query_pairs().next()?;
        (name == "db" && value == old).then_some(())
    };
    let mut to = reqwest::Url::parse("http://x/").expect("an address");
    to.query_pairs_mut().append_pair("db", new);
    let mut any = false;
    let parts = view.strip_prefix('#')?.split('&').map(|part| match of(part) {
        Some(()) => {
            any = true;
            to.query().unwrap_or_default()
        }
        None => part,
    });
    let text = parts.collect::<Vec<_>>().join("&");
    any.then(|| format!("#{text}"))
}

pub struct Own {
    path: PathBuf,
    /// Where the files people save go.
    downloads: PathBuf,
    /// What the window has to show before it gets anything: other programs on this computer do not know it.
    pub key: String,
    kept: Mutex<Kept>,
    /// Searches and dashboards people gave a name. None: the page has not given any yet.
    views: Mutex<Option<Vec<Link>>>,
    /// What people have to know about files that could not be read.
    pub lost: Vec<String>,
    pub updates: Updates,
}

impl Own {
    pub fn read(path: PathBuf, downloads: PathBuf) -> Result<Self, String> {
        let (kept, lost) = keep::read(&path)?;
        let (views, more) = keep::read(&path.with_file_name(VIEWS))?;
        let own = Self {
            path,
            downloads,
            key: crate::random(),
            kept: Mutex::new(kept),
            views: Mutex::new(views),
            lost: lost.into_iter().chain(more).collect(),
            updates: Updates::default(),
        };
        if own.port() == 0 {
            // (below the ports systems give to programs that do not care which one they get)
            let n = u16::from_str_radix(&crate::random()[..4], 16).expect("hexadecimal digits");
            own.change(|k| {
                k.port = 20_000 + n % 12_000;
                Ok(())
            })?;
        }
        Ok(own)
    }

    pub fn port(&self) -> u16 {
        self.kept.lock().unwrap().port
    }

    /// Whether new versions are looked for and loaded.
    pub fn wants_updates(&self) -> bool {
        !self.kept.lock().unwrap().no_updates
    }

    pub fn want_updates(&self, yes: bool) -> Result<(), String> {
        self.change(|k| {
            k.no_updates = !yes;
            Ok(())
        })?;
        self.updates.switch();
        Ok(())
    }

    pub fn views(&self) -> Option<Vec<Link>> {
        self.views.lock().unwrap().clone()
    }

    pub fn put_views(&self, all: Vec<Link>) -> Result<(), String> {
        if all.iter().any(|v| v.name.trim().is_empty() || !v.view.starts_with('#')) {
            return Err("What is saved needs a name and an address".into());
        }
        let mut views = self.views.lock().unwrap();
        keep::write(&self.path.with_file_name(VIEWS), &all)?;
        *views = Some(all);
        Ok(())
    }

    /// A database has another name, and what was saved leads to it all the same.
    pub fn rename_in_views(&self, old: &str, new: &str) -> Result<(), String> {
        let Some(mut all) = self.views() else { return Ok(()) };
        let mut any = false;
        for v in &mut all {
            if let Some(view) = led_to(&v.view, old, new) {
                (v.view, any) = (view, true);
            }
        }
        if any { self.put_views(all) } else { Ok(()) }
    }

    pub fn databases(&self) -> Vec<Database> {
        self.kept.lock().unwrap().databases.clone()
    }

    /// Adds a database, or puts it in the place of `old`.
    pub fn put(&self, old: Option<&str>, mut d: Database) -> Result<(), String> {
        config::check(&mut d)?;
        self.change(|k| {
            if old != Some(&d.name) && k.databases.iter().any(|x| x.name == d.name) {
                return Err(format!("There is a database {:?} already", d.name));
            }
            match k.databases.iter_mut().find(|x| Some(x.name.as_str()) == old) {
                Some(x) => *x = d,
                None => k.databases.push(d),
            }
            Ok(())
        })
    }

    pub fn remove(&self, name: &str) -> Result<(), String> {
        self.change(|k| {
            k.databases.retain(|d| d.name != name);
            Ok(())
        })
    }

    /// A new file in the folder for downloads. None is overwritten: "logs.csv", then "logs (2).csv".
    pub fn file(&self, name: &str) -> io::Result<(File, PathBuf)> {
        let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
        if name.is_empty() || name.len() > 200 || name.starts_with('.') || !name.chars().all(plain) {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                "This cannot be the name of a file",
            ));
        }
        let (stem, end) = name.rsplit_once('.').unwrap_or((name, "txt"));
        fs::create_dir_all(&self.downloads)?;
        for n in 1.. {
            let more = if n > 1 { format!(" ({n})") } else { String::new() };
            let path = self.downloads.join(format!("{stem}{more}.{end}"));
            match File::create_new(&path) {
                Ok(f) => return Ok((f, path)),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
        unreachable!("some number is free")
    }

    /// Nothing changes here when it cannot be written.
    fn change(&self, f: impl FnOnce(&mut Kept) -> Result<(), String>) -> Result<(), String> {
        let mut kept = self.kept.lock().unwrap();
        let mut next = kept.clone();
        f(&mut next)?;
        keep::write(&self.path, &next)?;
        *kept = next;
        Ok(())
    }
}
