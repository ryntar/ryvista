//! The databases of the desktop program: people add them in the window, and they are kept in a file.
//! It has addresses only, never a password.
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
};

use serde::{Deserialize, Serialize};

use crate::config::{self, Database};

#[derive(Serialize, Deserialize, Default, Clone)]
struct Kept {
    /// Where the page is served. The browser inside keeps saved views under the address, so it has to stay the same.
    port: u16,
    #[serde(default)]
    databases: Vec<Database>,
}

pub struct Own {
    path: PathBuf,
    /// What the window has to show before it gets anything: other programs on this computer do not know it.
    pub key: String,
    kept: Mutex<Kept>,
}

impl Own {
    pub fn read(path: PathBuf) -> Result<Self, String> {
        let kept = match fs::read(&path) {
            Ok(text) => serde_json::from_slice(&text).unwrap_or_else(|_| {
                // (nothing is thrown away: someone may want to mend it)
                let _ = fs::rename(&path, path.with_extension("broken"));
                Kept::default()
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Kept::default(),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        let own = Self {
            path,
            key: crate::random(),
            kept: Mutex::new(kept),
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

    /// Nothing changes here when it cannot be written.
    fn change(&self, f: impl FnOnce(&mut Kept) -> Result<(), String>) -> Result<(), String> {
        let mut kept = self.kept.lock().unwrap();
        let mut next = kept.clone();
        f(&mut next)?;
        write(&self.path, &serde_json::to_vec_pretty(&next).expect("plain data"))
            .map_err(|e| format!("{}: {e}", self.path.display()))?;
        *kept = next;
        Ok(())
    }
}

/// The old file stays whole until the new one is.
fn write(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let new = path.with_extension("new");
    fs::write(&new, data)?;
    fs::rename(&new, path)
}
