//! Files this program keeps what it has to know after a restart in. They say what someone reads and where, so no other user
//! of the computer can read them.
use std::{
    fs::{self, OpenOptions},
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

use serde::{Serialize, de::DeserializeOwned};

/// What the file has, or nothing yet. With it what people have to know, when there is a file nobody can read any longer.
pub fn read<T: DeserializeOwned + Default>(path: &Path) -> Result<(T, Option<String>), String> {
    let text = match fs::read(path) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok((T::default(), None)),
        // (what is in it may be whole: it is there again when the disk is, or when someone sets its rights right)
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    match serde_json::from_slice(&text) {
        Ok(data) => Ok((data, None)),
        Err(why) => {
            // (nothing is thrown away: someone may want to mend it)
            let kept = aside(path).map_err(|e| format!("{}: {why}, and {e}", path.display()))?;
            let text = format!(
                "{} cannot be read ({why}). What was in it is not there now, and the file is kept as {}",
                path.display(),
                kept.display()
            );
            eprintln!("ryvista: {text}");
            Ok((T::default(), Some(text)))
        }
    }
}

/// Why something cannot be written down, for as long as it cannot.
#[derive(Default)]
pub struct Trouble(Mutex<Option<(String, Instant)>>);

/// The same trouble is printed again after this.
const AGAIN: Duration = Duration::from_secs(60);

impl Trouble {
    /// Prints it when it is new, and then once a minute, however often it is tried.
    pub fn of(&self, r: &Result<(), String>) {
        let mut last = self.0.lock().unwrap();
        let Err(e) = r else {
            *last = None;
            return;
        };
        if !last
            .as_ref()
            .is_some_and(|(text, at)| text == e && at.elapsed() < AGAIN)
        {
            eprintln!("ryvista: {e}");
            *last = Some((e.clone(), Instant::now()));
        }
    }

    pub fn text(&self) -> Option<String> {
        self.0.lock().unwrap().as_ref().map(|(text, _)| text.clone())
    }
}

/// Gives a file a name of its own, next to where it was: `a.json.broken`, and then `a.json.broken-2`.
fn aside(path: &Path) -> io::Result<PathBuf> {
    let name = |n: u32| match n {
        1 => beside(path, "broken"),
        n => beside(path, &format!("broken-{n}")),
    };
    let free = (1..).map(name).find(|p| p.symlink_metadata().is_err());
    let free = free.expect("some number is free");
    fs::rename(path, &free)?;
    Ok(free)
}

pub fn text(data: &impl Serialize) -> Result<Vec<u8>, String> {
    serde_json::to_vec_pretty(data).map_err(|e| e.to_string())
}

pub fn write(path: &Path, data: &impl Serialize) -> Result<(), String> {
    put(path, &text(data)?)
}

/// What only one program may have at a time, for as long as it has this. None: another one has it. The system gives it back,
/// however a program ends.
pub fn only(path: &Path) -> Result<Option<fs::File>, String> {
    let path = beside(path, "lock");
    let wrong = |e: io::Error| format!("{}: {e}", path.display());
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder).map_err(wrong)?;
    }
    let mut open = OpenOptions::new();
    open.write(true).create(true).truncate(false);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut open, 0o600);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // (nobody else opens it then: "used by another process")
        match open.share_mode(0).open(&path) {
            Err(e) if e.raw_os_error() == Some(32) => Ok(None),
            file => file.map(Some).map_err(wrong),
        }
    }
    #[cfg(not(windows))]
    {
        let file = open.open(&path).map_err(wrong)?;
        #[cfg(unix)]
        if rustix::fs::flock(&file, rustix::fs::FlockOperation::NonBlockingLockExclusive)
            == Err(rustix::io::Errno::WOULDBLOCK)
        {
            return Ok(None);
        }
        // (where the disk knows nothing of this, it goes on without)
        Ok(Some(file))
    }
}

/// Another file for the same one: with its whole name, as "a.json" and "a.alerts" may stand side by side.
fn beside(path: &Path, what: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".");
    name.push(what);
    path.with_file_name(name)
}

/// The old file stays whole until the new one is.
pub fn put(path: &Path, text: &[u8]) -> Result<(), String> {
    let run = || -> io::Result<()> {
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder)?;
        }
        let new = beside(path, "new");
        // (one that was left behind may have other rights, or lead elsewhere)
        let _ = fs::remove_file(&new);
        let mut open = OpenOptions::new();
        open.write(true).create_new(true);
        // (on Windows the folder of the settings belongs to its user alone)
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut open, 0o600);
        let mut file = open.open(&new)?;
        file.write_all(text)?;
        file.sync_all()?;
        fs::rename(&new, path)
    };
    run().map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_lost_and_nobody_else_reads_it() {
        let folder = std::env::temp_dir().join(format!("ryvista-{}", crate::random()));
        let path = folder.join("a.json");
        for n in 1..3 {
            write(&path, &n).unwrap();
            assert_eq!(read::<u32>(&path).unwrap(), (n, None));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::{PermissionsExt, symlink};
            let rights = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(rights(&path), 0o600);
            // a link someone has put there is not followed
            symlink(folder.join("other"), folder.join("a.json.new")).unwrap();
            write(&path, &3).unwrap();
            assert!(!folder.join("other").exists());
        }
        for name in ["a.json.broken", "a.json.broken-2"] {
            fs::write(&path, name).unwrap();
            let (data, lost) = read::<u32>(&path).unwrap();
            assert!(data == 0 && lost.unwrap().contains(name));
            assert_eq!(fs::read_to_string(folder.join(name)).unwrap(), name);
        }
        assert_eq!(read::<u32>(&path).unwrap(), (0, None));
        // one that cannot be read now stays where it is (a folder is none for anybody, also for root)
        fs::create_dir(&path).unwrap();
        assert!(read::<u32>(&path).is_err() && path.is_dir());
        assert!(!folder.join("a.json.broken-3").exists());
        fs::remove_dir(&path).unwrap();
        let held = only(&path).unwrap();
        assert!(held.is_some() && only(&path).unwrap().is_none());
        drop(held);
        assert!(only(&path).unwrap().is_some());
        fs::remove_dir_all(folder).unwrap();
    }

    /// Two files that differ only in the end of their names, written at the same time.
    #[test]
    fn files_side_by_side_are_not_mixed_up() {
        let folder = std::env::temp_dir().join(format!("ryvista-{}", crate::random()));
        std::thread::scope(|all| {
            for name in ["files.json", "files.alerts"] {
                let path = folder.join(name);
                all.spawn(move || {
                    for _ in 0..100 {
                        write(&path, &name).unwrap();
                        assert_eq!(read::<String>(&path).unwrap(), (name.into(), None));
                    }
                });
            }
        });
        fs::remove_dir_all(folder).unwrap();
    }
}
