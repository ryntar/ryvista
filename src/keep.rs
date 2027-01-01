//! Files this program keeps what it has to know after a restart in. They say what someone reads and where, so no other user
//! of the computer can read them.
use std::{
    fs::{self, OpenOptions},
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
};

use serde::{Serialize, de::DeserializeOwned};

/// What the file has, or nothing yet. With it what people have to know, when there is a file nobody can read any longer.
pub fn read<T: DeserializeOwned + Default>(path: &Path) -> Result<(T, Option<String>), String> {
    let found = fs::read(path).map_err(|e| (e.kind() == ErrorKind::NotFound, e.to_string()));
    let found = found.and_then(|text| serde_json::from_slice(&text).map_err(|e| (false, e.to_string())));
    match found {
        Ok(data) => Ok((data, None)),
        Err((true, _)) => Ok((T::default(), None)),
        Err((_, why)) => {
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

/// Gives a file a name of its own, next to where it was: `a.broken`, and then `a.broken-2`.
fn aside(path: &Path) -> io::Result<PathBuf> {
    let name = |n: u32| path.with_extension(if n > 1 { format!("broken-{n}") } else { "broken".into() });
    let free = (1..).map(name).find(|p| p.symlink_metadata().is_err());
    let free = free.expect("some number is free");
    fs::rename(path, &free)?;
    Ok(free)
}

pub fn text(data: &impl Serialize) -> Vec<u8> {
    serde_json::to_vec_pretty(data).expect("plain data")
}

pub fn write(path: &Path, data: &impl Serialize) -> Result<(), String> {
    put(path, &text(data))
}

/// The old file stays whole until the new one is.
pub fn put(path: &Path, text: &[u8]) -> Result<(), String> {
    let run = || -> io::Result<()> {
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder)?;
        }
        let new = path.with_extension("new");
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
            symlink(folder.join("other"), folder.join("a.new")).unwrap();
            write(&path, &3).unwrap();
            assert!(!folder.join("other").exists());
        }
        for name in ["a.broken", "a.broken-2"] {
            fs::write(&path, name).unwrap();
            let (data, lost) = read::<u32>(&path).unwrap();
            assert!(data == 0 && lost.unwrap().contains(name));
            assert_eq!(fs::read_to_string(folder.join(name)).unwrap(), name);
        }
        assert_eq!(read::<u32>(&path).unwrap(), (0, None));
        fs::remove_dir_all(folder).unwrap();
    }
}
