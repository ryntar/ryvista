//! Files the desktop program keeps what people set up in.
use std::{
    fs::{self, OpenOptions},
    io::{self, ErrorKind, Write},
    path::Path,
};

use serde::{Serialize, de::DeserializeOwned};

/// What the file has, or nothing yet.
pub fn read<T: DeserializeOwned + Default>(path: &Path) -> Result<T, String> {
    match fs::read(path) {
        Ok(text) => Ok(serde_json::from_slice(&text).unwrap_or_else(|_| {
            // (nothing is thrown away: someone may want to mend it)
            let _ = fs::rename(path, path.with_extension("broken"));
            T::default()
        })),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// The old file stays whole until the new one is. `private`: no other user of the computer can read it.
pub fn write(path: &Path, data: &impl Serialize, private: bool) -> Result<(), String> {
    let run = || -> io::Result<()> {
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder)?;
        }
        let new = path.with_extension("new");
        let mut open = OpenOptions::new();
        open.write(true).create(true).truncate(true);
        #[cfg(unix)]
        if private {
            use std::os::unix::fs::OpenOptionsExt;
            // (one that was left behind may have other rights)
            let _ = fs::remove_file(&new);
            open.mode(0o600);
        }
        // (on Windows the folder of the settings belongs to its user alone)
        #[cfg(not(unix))]
        let _ = private;
        let mut file = open.open(&new)?;
        file.write_all(&serde_json::to_vec_pretty(data).expect("plain data"))?;
        file.sync_all()?;
        fs::rename(&new, path)
    };
    run().map_err(|e| format!("{}: {e}", path.display()))
}
