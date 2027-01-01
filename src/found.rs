//! Finds a file without being led somewhere else. Who may write into a folder of logs can put a link or a pipe there, in the
//! place of a file or of the folder itself, and this program may be allowed to read more than they are.
use std::{
    fs::{File, Metadata, OpenOptions},
    io,
    path::{Path, PathBuf},
};

/// A file as it was when it was looked at.
#[derive(Clone, Debug)]
pub struct Found {
    pub path: PathBuf,
    /// Where it really is, when the last name of the path is a link.
    pub real: Option<PathBuf>,
    /// What the system calls it, whatever its name is.
    pub id: String,
    pub len: u64,
    pub changed: i64,
    /// Whom it belongs to.
    pub owner: u32,
}

/// The only way a file is opened here. The name may have gone to something else since it was looked at: then there is no such
/// file any longer. It never waits, as a pipe would make it wait for ever.
pub fn open(path: &Path, id: &str) -> io::Result<File> {
    let mut how = OpenOptions::new();
    how.read(true);
    #[cfg(unix)]
    {
        use rustix::fs::OFlags;
        use std::os::unix::fs::OpenOptionsExt;
        how.custom_flags((OFlags::NONBLOCK | OFlags::NOCTTY).bits() as _);
    }
    let file = how.open(path)?;
    let m = file.metadata()?;
    match m.is_file() && id_of(&m) == id {
        true => Ok(file),
        false => Err(io::ErrorKind::NotFound.into()),
    }
}

#[cfg(unix)]
fn id_of(m: &Metadata) -> String {
    use std::os::unix::fs::MetadataExt;
    format!("{:x}:{:x}", m.dev(), m.ino())
}

/// (two files may have this in common: what stands before the place decides)
#[cfg(windows)]
fn id_of(m: &Metadata) -> String {
    use std::os::windows::fs::MetadataExt;
    format!("{:x}", m.creation_time())
}

#[cfg(not(any(unix, windows)))]
fn id_of(_: &Metadata) -> String {
    String::new()
}

/// Whether a link made by one user may lead to a file of another, for a program that runs as `me`: root made it, whom the file
/// belongs to, or the user of this program. (Linux has the same rule for /tmp, `protected_symlinks`.)
#[cfg(unix)]
pub fn trusts(link: u32, file: u32, me: u32) -> bool {
    link == 0 || link == me || link == file
}

#[cfg(unix)]
pub use steps::Folder;

#[cfg(unix)]
mod steps {
    use std::{
        ffi::{OsStr, OsString},
        io,
        os::{
            fd::OwnedFd,
            unix::ffi::{OsStrExt, OsStringExt},
        },
        path::{Component, Path, PathBuf},
    };

    use rustix::{
        fs::{AtFlags, FileType, Mode, OFlags, Stat, fstat, openat, readlinkat, stat, statat},
        io::Errno,
    };

    use super::{Found, trusts};

    /// So many links may follow each other, as in Linux.
    const LINKS: usize = 40;

    /// A folder that was reached name by name, with each link on the way looked at. The names in it are looked up in this very
    /// folder, also when its path leads to another one by now.
    pub struct Folder {
        fd: OwnedFd,
        /// What the setting calls it, and what it is without any link.
        path: PathBuf,
        real: PathBuf,
        /// Who made the links that led here.
        pub(super) links: Vec<u32>,
    }

    fn enter(at: impl std::os::fd::AsFd, name: &OsStr) -> io::Result<OwnedFd> {
        // (it is enough to be allowed to go through a folder: what it has in it need not be readable)
        #[cfg(any(target_os = "linux", target_os = "android"))]
        let way = OFlags::PATH;
        // (O_EXEC, which rustix does not name: with O_DIRECTORY it is O_SEARCH)
        #[cfg(target_vendor = "apple")]
        let way = OFlags::from_bits_retain(0x4000_0000);
        #[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
        let way = OFlags::RDONLY;
        let how = way | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        Ok(openat(at, name, how, Mode::empty())?)
    }

    /// The names of a path, the last one first.
    fn names(path: &Path) -> Vec<OsString> {
        let name = |c: Component| match c {
            Component::Normal(n) => Some(n.to_owned()),
            Component::ParentDir => Some("..".into()),
            _ => None,
        };
        path.components().rev().filter_map(name).collect()
    }

    impl Folder {
        fn root() -> io::Result<Self> {
            Ok(Self {
                fd: enter(rustix::fs::CWD, OsStr::new("/"))?,
                path: "/".into(),
                real: "/".into(),
                links: Vec::new(),
            })
        }

        pub fn of(path: &Path) -> io::Result<Self> {
            let (folder, file) = Self::root()?.walk(path)?;
            if file.is_some() {
                return Err(Errno::NOTDIR.into());
            }
            // (a few links of /proc lead elsewhere than they say)
            let (is, same) = (fstat(&folder.fd)?, stat(path)?);
            if (is.st_dev, is.st_ino) != (same.st_dev, same.st_ino) {
                return Err(io::Error::other("This path changes while it is read"));
            }
            Ok(Self {
                path: path.into(),
                ..folder
            })
        }

        /// Goes along a path from here. What is at its end, if that is no folder.
        fn walk(mut self, path: &Path) -> io::Result<(Self, Option<(OsString, Stat)>)> {
            let mut left = names(path);
            while let Some(name) = left.pop() {
                if name == ".." {
                    self.fd = enter(&self.fd, &name)?;
                    self.real.pop();
                    continue;
                }
                let s = statat(&self.fd, &name, AtFlags::SYMLINK_NOFOLLOW)?;
                match FileType::from_raw_mode(s.st_mode as _) {
                    FileType::Symlink => {
                        self.links.push(s.st_uid);
                        if self.links.len() > LINKS {
                            return Err(Errno::LOOP.into());
                        }
                        let to = readlinkat(&self.fd, &name, Vec::new())?;
                        let to = PathBuf::from(OsString::from_vec(to.into_bytes()));
                        if to.is_absolute() {
                            let links = std::mem::take(&mut self.links);
                            self = Self { links, ..Self::root()? };
                        }
                        left.extend(names(&to));
                    }
                    FileType::Directory => {
                        self.fd = enter(&self.fd, &name)?;
                        self.real.push(name);
                    }
                    _ if left.is_empty() => return Ok((self, Some((name, s)))),
                    _ => return Err(Errno::NOTDIR.into()),
                }
            }
            Ok((self, None))
        }

        /// What has this name here. None: a link on the way to it is not trusted.
        pub fn find(&self, name: &OsStr) -> io::Result<Option<Found>> {
            let s = statat(&self.fd, name, AtFlags::SYMLINK_NOFOLLOW)?;
            let (mut real, mut links, mut s) = (None, self.links.clone(), s);
            if FileType::from_raw_mode(s.st_mode as _) == FileType::Symlink {
                let here = Self {
                    fd: self.fd.try_clone()?,
                    path: PathBuf::new(),
                    real: self.real.clone(),
                    links,
                };
                let (folder, file) = here.walk(Path::new(name))?;
                let Some((name, at)) = file else {
                    return Err(io::Error::other("This is no file"));
                };
                real = Some(folder.real.join(name));
                (links, s) = (folder.links, at);
            }
            if FileType::from_raw_mode(s.st_mode as _) != FileType::RegularFile {
                return Err(io::Error::other("This is no file"));
            }
            let me = rustix::process::geteuid().as_raw();
            if !links.iter().all(|link| trusts(*link, s.st_uid, me)) {
                return Ok(None);
            }
            #[allow(clippy::unnecessary_cast, reason = "each system has its own numbers here")]
            Ok(Some(Found {
                path: self.path.join(name),
                real,
                // (as std has it for the same file)
                id: format!("{:x}:{:x}", s.st_dev as u64, s.st_ino as u64),
                len: s.st_size as u64,
                changed: s.st_mtime as i64 * 1000 + s.st_mtime_nsec as i64 / 1_000_000,
                owner: s.st_uid,
            }))
        }
    }

    /// (what is no UTF-8 stays what it is)
    pub fn bytes(path: &Path) -> Vec<u8> {
        path.as_os_str().as_bytes().to_vec()
    }

    pub fn path(bytes: Vec<u8>) -> PathBuf {
        OsString::from_vec(bytes).into()
    }
}

#[cfg(not(unix))]
pub struct Folder(PathBuf);

#[cfg(not(unix))]
impl Folder {
    pub fn of(path: &Path) -> io::Result<Self> {
        Ok(Self(path.into()))
    }

    pub fn find(&self, name: &std::ffi::OsStr) -> io::Result<Option<Found>> {
        let path = self.0.join(name);
        let m = std::fs::metadata(&path)?;
        if !m.is_file() {
            return Err(io::Error::other("This is no file"));
        }
        let changed = m
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
        Ok(Some(Found {
            path,
            real: None,
            id: id_of(&m),
            len: m.len(),
            changed: changed.map_or(0, |t| t.as_millis() as i64),
            owner: 0,
        }))
    }
}

impl Found {
    /// None: a link that is not trusted.
    pub fn of(path: &Path) -> io::Result<Option<Self>> {
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
            return Err(io::Error::other("This is no file"));
        };
        Folder::of(folder)?.find(name)
    }

    /// The name of the file itself, and not of a link to it.
    pub fn name(&self) -> String {
        name(self.real.as_ref().unwrap_or(&self.path))
    }
}

pub fn name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// A path in a file of ours: as text, and as the bytes it consists of when it is none. Names of files may be anything.
pub mod as_text {
    use std::path::{Path, PathBuf};

    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize, Deserialize)]
    #[serde(untagged)]
    enum Written {
        Text(String),
        #[cfg(unix)]
        Bytes(Vec<u8>),
    }

    pub fn serialize<S: Serializer>(path: &Path, s: S) -> Result<S::Ok, S::Error> {
        let written = match path.to_str() {
            Some(text) => Written::Text(text.into()),
            #[cfg(unix)]
            None => Written::Bytes(super::steps::bytes(path)),
            #[cfg(not(unix))]
            None => Written::Text(path.to_string_lossy().into_owned()),
        };
        written.serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<PathBuf, D::Error> {
        Ok(match Written::deserialize(d)? {
            Written::Text(text) => text.into(),
            #[cfg(unix)]
            Written::Bytes(bytes) => super::steps::path(bytes),
        })
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
        time::{Duration, Instant},
    };

    use super::*;

    fn folder() -> PathBuf {
        let path = std::env::temp_dir().join(format!("ryvista-{}", &crate::random()[..12]));
        fs::create_dir_all(path.join("real/in")).unwrap();
        // (on a Mac the folder itself is behind a link)
        path.canonicalize().unwrap()
    }

    #[test]
    fn every_link_on_the_way_is_looked_at() {
        let f = folder();
        fs::write(f.join("real/in/a.log"), "x").unwrap();
        symlink("real", f.join("one")).unwrap();
        symlink(f.join("one/../one/in"), f.join("two")).unwrap();
        symlink("two/a.log", f.join("three")).unwrap();
        symlink("four", f.join("four")).unwrap();
        for (path, links, real) in [("real/in/a.log", 0, false), ("two/a.log", 3, false), ("three", 0, true)] {
            let path = f.join(path);
            let found = Found::of(&path).unwrap().unwrap();
            assert_eq!(found.path, path);
            assert_eq!(found.real, real.then(|| f.join("real/in/a.log")), "{path:?}");
            assert_eq!(found.id, id_of(&fs::metadata(&path).unwrap()));
            assert_eq!(found.len, 1);
            let (folder, name) = (Folder::of(path.parent().unwrap()).unwrap(), path.file_name().unwrap());
            assert!(folder.find(name).unwrap().is_some());
            // (all of them are this user's: how many there were tells that none was passed over)
            assert_eq!(folder.links.len(), links, "{path:?}");
        }
        assert!(Found::of(&f.join("four")).is_err() && Found::of(&f.join("four/x")).is_err());
        assert!(Found::of(&f.join("real")).is_err() && Found::of(&f.join("none")).is_err());
        for (link, file, me, yes) in [
            (0, 5, 7, true),
            (7, 5, 7, true),
            (5, 5, 7, true),
            (6, 5, 7, false),
            (6, 0, 0, false),
        ] {
            assert_eq!(trusts(link, file, me), yes, "{link} {file} {me}");
        }
        fs::remove_dir_all(f).unwrap();
    }

    /// A folder one may go through, and not see what is in it.
    #[test]
    fn a_folder_that_does_not_show_its_names() {
        let f = folder();
        fs::write(f.join("real/in/a.log"), "x").unwrap();
        fs::set_permissions(f.join("real"), fs::Permissions::from_mode(0o100)).unwrap();
        let found = Found::of(&f.join("real/in/a.log"));
        fs::set_permissions(f.join("real"), fs::Permissions::from_mode(0o700)).unwrap();
        assert!(found.unwrap().is_some());
        fs::remove_dir_all(f).unwrap();
    }

    #[test]
    fn a_pipe_is_not_waited_for() {
        let f = folder();
        let path = f.join("a.log");
        fs::write(&path, "x").unwrap();
        let id = Found::of(&path).unwrap().unwrap().id;
        assert!(open(&path, &id).is_ok() && open(&path, "0:0").is_err());
        fs::remove_file(&path).unwrap();
        let made = std::process::Command::new("mkfifo").arg(&path).status().unwrap();
        assert!(made.success());
        let began = Instant::now();
        assert!(open(&path, &id).is_err() && Found::of(&path).is_err());
        assert!(began.elapsed() < Duration::from_secs(1));
        fs::remove_dir_all(f).unwrap();
    }

    #[test]
    fn a_name_that_is_no_text_is_kept() {
        #[derive(serde::Serialize, serde::Deserialize)]
        struct Kept(#[serde(with = "as_text")] PathBuf);
        for bytes in [&b"/logs/caf\xe9.log"[..], "/logs/é.log".as_bytes()] {
            let path = steps::path(bytes.to_vec());
            let text = serde_json::to_string(&Kept(path.clone())).unwrap();
            assert_eq!(serde_json::from_str::<Kept>(&text).unwrap().0, path, "{text}");
        }
    }
}
