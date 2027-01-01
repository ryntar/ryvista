//! Which files are followed, and how far each of them was read: also when it gets another name, is copied and emptied, or is
//! written anew.
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File, Metadata},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::{Duration, Instant, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::lines::{End, Lines, Record, moment, number};

/// What is read at once, and the longest line.
pub const PIECE: usize = 1 << 20;
const LONG: usize = 4 << 20;
/// So much before the place tells whether it is the same file.
const MARK: u64 = 1024;
/// A file with less than this is not recognised as a copy of another one.
const ENOUGH: u64 = 256;
/// So long a new file with less waits: a copy that is just being made begins like this.
const YOUNG: i64 = 3000;
/// So many copies of one file are remembered.
const COPIES: usize = 20;
/// The most files of one folder.
pub const MOST: usize = 2000;
/// Nothing came for so long: the last document is finished.
const QUIET: Duration = Duration::from_millis(1500);
/// And so long: also a line without an end.
const LAST: Duration = Duration::from_secs(10);
/// A file that is gone is looked for in the whole folder for a minute: names may have changed while the folder was read.
const SOUGHT: i64 = 60_000;
/// So many zeros in front of a text are a hole: a program went on at its old place in a file that was emptied.
const HOLE: usize = 64;
/// And it is remembered for a week.
const REMEMBERED: i64 = 7 * 86_400_000;
const PACKED: [&str; 9] = ["gz", "zip", "bz2", "xz", "zst", "lz4", "7z", "tgz", "br"];

/// How far a file was read.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Place {
    pub path: PathBuf,
    /// What the system calls it, whatever its name is.
    id: String,
    /// The documents of this file have names that begin with this.
    pub token: String,
    pub offset: u64,
    /// What stands before the place.
    mark: u64,
    /// How it begins: so many bytes, and a number for them. For a file of which nothing was read.
    #[serde(default)]
    head: (u64, u64),
    /// When the file was there the last time.
    seen: i64,
    /// Why it is never read.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// Why it could not be read just now.
    #[serde(skip)]
    pub trouble: String,
    #[serde(skip)]
    pub len: u64,
    #[serde(skip)]
    changed: i64,
    /// Since when nothing came.
    #[serde(skip)]
    still: Option<Instant>,
    #[serde(skip)]
    lines: Lines,
    #[serde(skip)]
    gone: bool,
    /// The name it had when it was found, if that one fits and the one it has now does not.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    root: String,
    /// What the system calls the copies of this file that were seen, each with nothing of its own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    copies: Vec<String>,
    /// What is in the file now is left out: only what comes is read.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    skip: bool,
    /// The file is known to have nothing but zeros up to here.
    #[serde(skip)]
    zeros: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Places {
    /// The files were looked at before: what appears from now on is read from its beginning.
    started: bool,
    /// Until then the whole folder is searched for what had another name.
    #[serde(skip)]
    search: Option<i64>,
    pub files: Vec<Place>,
    /// Documents that were written, and lines the database did not take.
    #[serde(default)]
    pub written: u64,
    #[serde(default)]
    pub failed: u64,
    /// What the documents say of where they come from: another computer may have the same path and the same index.
    #[serde(default)]
    pub source: String,
    /// When these files were followed the last time, if they are not any longer. What is known of them is kept for a while:
    /// without it each line would be there twice when someone follows them again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left: Option<i64>,
    /// Nobody knows how far these files were read.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub lost: bool,
}

/// What fits a pattern.
struct Seen {
    files: Vec<Found>,
    /// So many more than are followed.
    more: usize,
    /// Links that are not trusted.
    links: usize,
}

/// What a look at the files has found.
pub struct Look {
    /// There are files that were not known.
    pub came: bool,
    pub more: usize,
    pub links: usize,
}

/// A piece of a file as documents.
pub struct Piece {
    pub docs: Vec<Record>,
    pub from: u64,
    pub to: u64,
    mark: u64,
    /// The bytes the file begins with, when this is its first piece.
    head: (u64, u64),
    lines: Lines,
}

#[derive(Clone)]
struct Found {
    path: PathBuf,
    id: String,
    len: u64,
    changed: i64,
}

impl Found {
    /// None: a link that is not trusted. It leads to a file only when who made it may decide that: root, whom the file
    /// belongs to, or the user of this program. Else whoever may write into the folder could have any file shown that this
    /// program can read. (Linux has the same rule for /tmp, `protected_symlinks`.)
    fn of(path: PathBuf) -> io::Result<Option<Self>> {
        // (the file first and the link after it: who changes them in between gets nothing. And what is read later has to
        // have the number of this file)
        let m = fs::metadata(&path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let link = fs::symlink_metadata(&path)?;
            let trusted = if link.is_symlink() {
                let me = rustix::process::geteuid().as_raw();
                trusts(link.uid(), m.uid(), me)
            } else {
                id_of(&link) == id_of(&m)
            };
            if !trusted {
                return Ok(None);
            }
        }
        if !m.is_file() {
            return Err(io::Error::other("This is no file"));
        }
        let changed = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok());
        Ok(Some(Self {
            path,
            id: id_of(&m),
            len: m.len(),
            changed: changed.map_or(0, |t| t.as_millis() as i64),
        }))
    }
}

/// Whether a link made by one user may lead to a file of another, for a program that runs as `me`.
#[cfg(unix)]
fn trusts(link: u32, file: u32, me: u32) -> bool {
    link == 0 || link == me || link == file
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

/// Whether a file is followed already, under a name it had a moment ago.
fn followed(all: &[Place], f: &Found) -> bool {
    cfg!(unix) && all.iter().any(|t| !t.gone && t.id == f.id)
}

/// A file, a folder, or names with * and ? in a folder.
#[derive(Clone, Debug, PartialEq)]
pub struct Pattern {
    pub folder: PathBuf,
    /// None: all files that look like text.
    name: Option<String>,
}

impl Pattern {
    pub fn of(text: &str) -> Result<Self, String> {
        let path = full(text)?;
        if path.is_dir() {
            return Ok(Self {
                folder: path,
                name: None,
            });
        }
        let wrong = || format!("{text} is no file");
        let name = path.file_name().and_then(|n| n.to_str()).ok_or_else(wrong)?.to_string();
        let folder = path.parent().ok_or_else(wrong)?.to_path_buf();
        if folder.to_string_lossy().contains('*') {
            return Err("Only the name of the file can have a * in it, not the folders".into());
        }
        if packed(&name) {
            return Err("This file is packed, and nothing is added to it any longer. Use \"Load a file\"".into());
        }
        Ok(Self {
            folder,
            name: Some(name),
        })
    }

    fn fits(&self, name: &str) -> bool {
        match &self.name {
            None => !name.starts_with('.') && !packed(name),
            Some(n) if n.contains(['*', '?']) => wild(n, name) && !packed(name),
            Some(n) => n == name,
        }
    }

    /// A single file: what is wrong with it is told.
    fn single(&self) -> Option<PathBuf> {
        let name = self.name.as_ref().filter(|n| !n.contains(['*', '?']))?;
        Some(self.folder.join(name))
    }

    /// The files that fit, the newest first.
    fn files(&self) -> Result<Seen, String> {
        if let Some(path) = self.single() {
            let files = match Found::of(path) {
                Ok(Some(f)) => vec![f],
                Ok(None) => return Err("This is a link, and neither you nor the owner of the file made it. Write the path of the file itself".into()),
                Err(e) if e.kind() == io::ErrorKind::NotFound && self.folder.is_dir() => vec![],
                Err(e) => return Err(told(&e)),
            };
            return Ok(Seen {
                files,
                more: 0,
                links: 0,
            });
        }
        let (mut all, links) = self.list(|name| self.fits(name))?;
        // (a name that leads to another file of the folder is the same file)
        if cfg!(unix) {
            all.sort_by(|a, b| (&a.id, &a.path).cmp(&(&b.id, &b.path)));
            all.dedup_by(|a, b| a.id == b.id);
        }
        all.sort_by(|a, b| b.changed.cmp(&a.changed).then_with(|| a.path.cmp(&b.path)));
        let more = all.len().saturating_sub(MOST);
        all.truncate(MOST);
        Ok(Seen {
            files: all,
            more,
            links,
        })
    }

    /// Files of the folder, and how many links were left out.
    fn list(&self, wanted: impl Fn(&str) -> bool) -> Result<(Vec<Found>, usize), String> {
        let wrong = |e: io::Error| format!("{}: {}", self.folder.display(), told(&e));
        let (mut all, mut links) = (Vec::new(), 0);
        for entry in fs::read_dir(&self.folder).map_err(wrong)? {
            let entry = entry.map_err(wrong)?;
            if !wanted(&entry.file_name().to_string_lossy()) {
                continue;
            }
            match Found::of(entry.path()) {
                Ok(Some(f)) => all.push(f),
                Ok(None) => links += 1,
                Err(_) => {}
            }
        }
        Ok((all, links))
    }
}

/// What the system says, without its number.
pub fn told(e: &io::Error) -> String {
    match e.kind() {
        io::ErrorKind::NotFound => "There is no such file or folder".into(),
        io::ErrorKind::PermissionDenied => "Ryvista is not allowed to read this".into(),
        _ => e.to_string(),
    }
}

/// The whole path, also from ~/logs.
pub fn full(text: &str) -> Result<PathBuf, String> {
    let text = text.trim();
    let path = match text.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with(['/', '\\']) => {
            let home = std::env::home_dir().ok_or("There is no home folder")?;
            home.join(rest.trim_start_matches(['/', '\\']))
        }
        _ => PathBuf::from(text),
    };
    if !path.is_absolute() {
        return Err(format!(
            "{text:?}: write the whole path of the file, from the beginning"
        ));
    }
    Ok(path)
}

pub fn packed(name: &str) -> bool {
    let end = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    end.is_some_and(|e| PACKED.contains(&e.as_str()))
}

/// Whether a name fits a pattern with * and ?.
pub fn wild(pattern: &str, name: &str) -> bool {
    let (p, n): (Vec<char>, Vec<char>) = (pattern.chars().collect(), name.chars().collect());
    let (mut i, mut j, mut star) = (0, 0, None);
    while j < n.len() {
        if i < p.len() && p[i] == '*' {
            star = Some((i, j));
            i += 1;
        } else if i < p.len() && (p[i] == '?' || p[i] == n[j]) {
            (i, j) = (i + 1, j + 1);
        } else if let Some((at, from)) = star {
            star = Some((at, from + 1));
            (i, j) = (at + 1, from + 1);
        } else {
            return false;
        }
    }
    p[i..].iter().all(|c| *c == '*')
}

/// Where the line begins that is the last one of so many bytes. In a file without lines it is their end.
fn last_line(file: &mut File, len: u64) -> io::Result<u64> {
    const FAR: u64 = 64 << 10;
    let from = len.saturating_sub(FAR);
    let mut bytes = vec![0; (len - from) as usize];
    file.seek(SeekFrom::Start(from))?;
    file.read_exact(&mut bytes)?;
    Ok(match bytes.iter().rposition(|b| *b == b'\n') {
        Some(at) => from + at as u64 + 1,
        None if from == 0 => 0,
        None => len,
    })
}

fn mark_of(file: &mut File, offset: u64) -> io::Result<u64> {
    let from = offset.saturating_sub(MARK);
    let mut bytes = vec![0; (offset - from) as usize];
    file.seek(SeekFrom::Start(from))?;
    file.read_exact(&mut bytes)?;
    Ok(number(&bytes))
}

impl Place {
    fn new(f: &Found, offset: u64) -> Self {
        Self {
            path: f.path.clone(),
            id: f.id.clone(),
            token: crate::random()[..20].into(),
            offset,
            mark: 0,
            head: (0, 0),
            seen: 0,
            note: String::new(),
            trouble: String::new(),
            len: f.len,
            changed: f.changed,
            still: Some(Instant::now()),
            lines: Lines::default(),
            gone: false,
            root: String::new(),
            copies: Vec::new(),
            skip: false,
            zeros: 0,
        }
    }

    /// From here on only what comes. A line that is not finished yet belongs to that.
    fn at_end(&mut self) {
        self.skip = false;
        self.again();
        let found = File::open(&self.path).and_then(|mut f| {
            let at = last_line(&mut f, self.len)?;
            Ok((at, mark_of(&mut f, at)?))
        });
        (self.offset, self.mark) = found.unwrap_or((self.len, 0));
    }

    /// Goes over zeros the file begins with, when something comes after them. False when nothing does so far.
    fn over_zeros(&mut self, file: &mut File) -> io::Result<bool> {
        let mut begin = [0; HOLE];
        file.seek(SeekFrom::Start(0))?;
        if file.read(&mut begin)? < HOLE || begin != [0; HOLE] {
            return Ok(true);
        }
        let mut piece = vec![0; PIECE];
        file.seek(SeekFrom::Start(self.zeros))?;
        loop {
            let n = file.read(&mut piece)?;
            if n == 0 {
                return Ok(false);
            }
            if let Some(at) = piece[..n].iter().position(|b| *b != 0) {
                let at = self.zeros + at as u64;
                (self.offset, self.mark, self.zeros) = (at, mark_of(file, at)?, 0);
                return Ok(true);
            }
            self.zeros += n as u64;
        }
    }

    /// Whether what was read of this file is in `f`.
    fn goes_on_in(&self, f: &Found) -> bool {
        if f.len < self.offset {
            return false;
        }
        // (nothing has changed since it was looked at)
        if self.still.is_some() && (&self.path, &self.id, self.len, self.changed) == (&f.path, &f.id, f.len, f.changed)
        {
            return true;
        }
        let (at, mark) = match self.offset {
            0 => self.head,
            n => (n, self.mark),
        };
        if at == 0 {
            return self.id == f.id;
        }
        if f.len < at {
            return false;
        }
        // (a file that cannot be read now is not taken for another one)
        File::open(&f.path)
            .and_then(|mut file| mark_of(&mut file, at))
            .map_or(self.id == f.id && self.path == f.path, |m| m == mark)
    }

    /// Enough is known of it to find it in a copy.
    fn sure(&self) -> bool {
        self.offset.max(self.head.0) >= ENOUGH
    }

    /// Notes how the file begins, before anything of it is sent. True when this is new.
    fn begins(&mut self) -> bool {
        let n = self.len.min(MARK);
        let found = (n > self.head.0).then(|| File::open(&self.path).and_then(|mut f| mark_of(&mut f, n)).ok());
        if let Some(mark) = found.flatten() {
            self.head = (n, mark);
            return true;
        }
        false
    }

    /// Whether `f` is a copy of this file that is being made, or was: then this one is emptied in a moment, and is found again in
    /// the copy. A file with more in it than this one has is none, however it begins.
    fn copied_to(&self, f: &Found) -> bool {
        if f.len < ENOUGH || f.id == self.id && f.path == self.path {
            return false;
        }
        // (as it is now: when `f` was looked at a moment ago, it could not have more)
        match Found::of(self.path.clone()) {
            Ok(Some(now)) if now.id == self.id && now.len >= self.len => {
                let of = |path: &Path| File::open(path).and_then(|mut file| mark_of(&mut file, f.len));
                f.len <= now.len && matches!((of(&f.path), of(&self.path)), (Ok(a), Ok(b)) if a == b)
            }
            // (it was emptied or got another name since the folder was read: the next look knows which is which)
            _ => self.sure() && self.goes_on_in(f),
        }
    }

    fn now_in(&mut self, f: &Found, now: i64) {
        if self.still.is_none() || self.len != f.len || self.changed != f.changed {
            self.still = Some(Instant::now());
        }
        if f.len < self.len {
            self.note.clear();
        }
        (self.path, self.id) = (f.path.clone(), f.id.clone());
        (self.len, self.changed, self.seen, self.gone) = (f.len, f.changed, now, false);
    }

    pub fn left(&self) -> u64 {
        if self.gone || !self.note.is_empty() {
            return 0;
        }
        self.len.saturating_sub(self.offset)
    }

    /// The next documents, or nothing for now.
    pub fn read(&mut self) -> Result<Option<Piece>, String> {
        if self.left() == 0 {
            return Ok(None);
        }
        let wrong = |e: io::Error| told(&e);
        let mut file = match File::open(&self.path) {
            // (the next look finds it, or it is gone)
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            f => f.map_err(wrong)?,
        };
        // (since it was looked at, the name may have gone to another file)
        if id_of(&file.metadata().map_err(wrong)?) != self.id {
            return Ok(None);
        }
        let first = self.offset == 0;
        if first && !self.over_zeros(&mut file).map_err(wrong)? {
            return Ok(None);
        }
        let still = self.still.map_or(Duration::ZERO, |t| t.elapsed());
        let before = self.offset.min(MARK);
        let mut most = PIECE;
        loop {
            // what is before the place is read along: it says whether the file was emptied in the meantime
            file.seek(SeekFrom::Start(self.offset - before)).map_err(wrong)?;
            let mut all = Vec::with_capacity(before as usize + most.min(self.left() as usize + 1));
            (&mut file)
                .take(before + most as u64)
                .read_to_end(&mut all)
                .map_err(wrong)?;
            let before = before as usize;
            if all.len() <= before || (before > 0 && number(&all[..before]) != self.mark) {
                return Ok(None);
            }
            let begun = self.head.0 as usize;
            if self.offset == 0 && all.get(..begun).is_none_or(|b| begun > 0 && number(b) != self.head.1) {
                return Ok(None);
            }
            let bytes = &all[before..];
            if first && bytes.iter().take(MARK as usize).any(|b| *b == 0) {
                self.note = "This is no text".into();
                return Ok(None);
            }
            let cut = bytes.len() == most;
            let end = match still {
                _ if cut => End::Open,
                t if t >= LAST => End::Last,
                t if t >= QUIET => End::Quiet,
                _ => End::Open,
            };
            let mut lines = self.lines.clone();
            let written = moment(self.changed);
            let (mut docs, mut used) = lines.read(bytes, end, &written);
            if used == 0 && cut {
                if most < LONG {
                    most = LONG;
                    continue;
                }
                // (one line without an end: it is taken in parts)
                (docs, used) = lines.read(bytes, End::Last, &written);
            }
            if used == 0 {
                return Ok(None);
            }
            let read = &all[..before + used];
            let first = read.len().min(MARK as usize);
            return Ok(Some(Piece {
                docs,
                head: (first as u64, number(&read[..first])),
                from: self.offset,
                to: self.offset + used as u64,
                mark: number(&read[read.len().saturating_sub(MARK as usize)..]),
                lines,
            }));
        }
    }

    /// Before the first piece is sent: notes how the file begins. True when this has to be kept first, so that the file is
    /// known again whatever happens next.
    pub fn starts(&mut self, p: &Piece) -> bool {
        let new = p.from == 0 && p.head.0 > self.head.0;
        if new {
            self.head = p.head;
        }
        new
    }

    /// The documents of a piece are in the database.
    pub fn done(&mut self, p: Piece) {
        (self.offset, self.mark, self.lines) = (p.to, p.mark, p.lines);
    }

    /// From the beginning again. The documents keep their names, so none is there twice.
    fn again(&mut self) {
        (self.offset, self.mark, self.head, self.lines) = (0, 0, (0, 0), Lines::default());
        self.zeros = 0;
        self.note.clear();
    }

    /// What someone should know of this file.
    pub fn said(&self) -> &str {
        match (self.note.as_str(), self.trouble.as_str()) {
            ("", "") if self.lines.odd => "Some letters cannot be read: this file is not written in UTF-8",
            ("", trouble) => trouble,
            (note, _) => note,
        }
    }
}

impl Places {
    /// Looks at what is there now.
    pub fn look(&mut self, p: &Pattern, from_start: bool, now: i64) -> Result<Look, String> {
        let Seen { mut files, more, links } = p.files()?;
        let fitting = files.len();
        // files that had a name that fits are read to their end
        for t in self.files.iter().filter(|t| !t.root.is_empty() && !t.gone) {
            if let Ok(Some(f)) = Found::of(t.path.clone())
                && !files.iter().any(|x| x.path == f.path)
            {
                files.push(f);
            }
        }
        let mut taken = vec![false; files.len()];
        let mut lost: Vec<usize> = Vec::new();
        // (there may be thousands of them: each finds its own without a look at all the others)
        let (mut names, mut ids) = (HashMap::new(), HashMap::<&str, Vec<usize>>::new());
        for (n, f) in files.iter().enumerate() {
            names.entry(f.path.as_path()).or_insert(n);
            ids.entry(f.id.as_str()).or_default().push(n);
        }
        for (i, t) in self.files.iter_mut().enumerate() {
            let by_name = names.get(t.path.as_path()).copied();
            let others = ids.get(t.id.as_str()).into_iter().flatten().copied();
            let found = by_name.into_iter().filter(|n| files[*n].id == t.id).chain(others);
            match found.into_iter().find(|n| !taken[*n] && t.goes_on_in(&files[*n])) {
                Some(n) => {
                    taken[n] = true;
                    t.now_in(&files[n], now);
                }
                None if !t.gone || now - t.seen < SOUGHT => lost.push(i),
                None => {}
            }
        }
        // names have changed, now or while nobody was looking: what is missing may be anywhere in the folder
        if !lost.is_empty() || self.search.is_none() {
            self.search = Some(now + SOUGHT);
        }
        if self.search.is_some_and(|until| now < until) && !self.files.is_empty() {
            let known: HashSet<PathBuf> = files.iter().map(|f| f.path.clone()).collect();
            for f in p.list(|name| !packed(name))?.0 {
                if !known.contains(&f.path) {
                    files.push(f);
                    taken.push(false);
                }
            }
        }
        for i in lost {
            let t = &mut self.files[i];
            let same = (0..files.len()).filter(|n| files[*n].id == t.id);
            let copies = (0..files.len()).filter(|n| files[*n].id != t.id && t.sure());
            let found = same.chain(copies).find(|n| !taken[*n] && t.goes_on_in(&files[*n]));
            let Some(n) = found else {
                t.gone = true;
                continue;
            };
            taken[n] = true;
            if n < fitting {
                t.root.clear();
            } else if t.root.is_empty() {
                t.root = t.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            }
            t.now_in(&files[n], now);
        }
        for t in self.files.iter_mut().filter(|t| t.skip && !t.gone) {
            t.at_end();
        }
        let mut new = Vec::new();
        for (n, f) in files.iter().enumerate() {
            // (a copy that was made while this one was still read: it has less in it than is known, also when this one is gone)
            let copy = |t: &Place| t.copies.contains(&f.id) && f.len <= t.offset || !t.gone && t.copied_to(f);
            if taken[n] || followed(&self.files, f) {
                continue;
            }
            let mut root = String::new();
            if n >= fitting {
                // "a.log" became "a.log.2", and this "a.log.1" is newer: it had the name in between
                let name = f.path.file_name().unwrap_or_default().to_string_lossy();
                let after =
                    |t: &&Place| !t.root.is_empty() && !t.gone && f.changed > t.changed && name.starts_with(&t.root);
                match self.files.iter().find(after) {
                    Some(t) => root = t.root.clone(),
                    None => continue,
                }
            }
            let young = f.len < ENOUGH && (0..YOUNG).contains(&(now - f.changed));
            if let Some(t) = self.files.iter_mut().find(|t| copy(t)) {
                if !t.copies.contains(&f.id) {
                    t.copies.push(f.id.clone());
                    t.copies.drain(..t.copies.len().saturating_sub(COPIES));
                }
                continue;
            }
            if young && self.files.iter().any(|t| !t.gone && t.sure()) {
                continue;
            }
            let mut t = Place::new(f, 0);
            t.root = root;
            if !self.started && !from_start {
                t.at_end();
            }
            t.now_in(f, now);
            new.push(t);
        }
        let mut came = !new.is_empty() || !self.started;
        // (the oldest first, as they were written)
        new.sort_by_key(|t| t.changed);
        self.files.extend(new);
        for t in self.files.iter_mut().filter(|t| t.offset == 0 && t.head.0 < MARK) {
            came |= t.begins();
        }
        self.started = true;
        self.files.retain(|t| !t.gone || now - t.seen < REMEMBERED);
        // (where files come and go all day, those that were gone the longest are forgotten first)
        let mut gone: Vec<i64> = self.files.iter().filter(|t| t.gone).map(|t| t.seen).collect();
        if gone.len() > MOST {
            gone.sort_unstable_by(|a, b| b.cmp(a));
            let (oldest, mut room) = (gone[MOST - 1], MOST);
            self.files.retain(|t| {
                let stays = !t.gone || t.seen >= oldest && room > 0;
                room -= usize::from(t.gone && stays);
                stays
            });
        }
        Ok(Look { came, more, links })
    }

    /// Everything from the beginning. Files that are gone are forgotten.
    pub fn again(&mut self) {
        self.files.retain(|t| !t.gone);
        self.files.iter_mut().for_each(Place::again);
        (self.written, self.failed, self.lost) = (0, 0, false);
    }

    /// Someone follows these files again.
    pub fn back(&mut self, from_start: bool) {
        self.left = None;
        if from_start {
            return self.again();
        }
        self.started = false;
        self.files.iter_mut().for_each(|t| t.skip = true);
    }

    /// Those that are there.
    pub fn there(&self) -> impl Iterator<Item = &Place> {
        self.files.iter().filter(|t| !t.gone)
    }

    /// What the page shows before a file is followed: how many files fit, their bytes, and the first documents.
    pub fn preview(p: &Pattern) -> Result<(usize, u64, Vec<Record>, String), String> {
        let Seen { files, more, .. } = p.files()?;
        let bytes = files.iter().map(|f| f.len).sum();
        let (mut docs, mut note) = (Vec::new(), String::new());
        for f in files.iter().filter(|f| f.len > 0).take(5) {
            let mut head = Vec::new();
            let read = File::open(&f.path).and_then(|x| x.take(64 << 10).read_to_end(&mut head));
            match read {
                Err(e) => note = told(&e),
                Ok(_) if head.len() >= HOLE && head[..HOLE] == [0; HOLE] => {
                    note = "This file begins with a hole, which is left out".into();
                }
                Ok(_) if head.iter().take(MARK as usize).any(|b| *b == 0) => note = "This is no text".into(),
                Ok(n) => {
                    let end = if (n as u64) < f.len { End::Open } else { End::Last };
                    docs = Lines::default().read(&head, end, &moment(f.changed)).0;
                    docs.truncate(3);
                    note.clear();
                    break;
                }
            }
        }
        Ok((files.len() + more, bytes, docs, note))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("ryvista-{}", &crate::random()[..12]));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn add(&self, name: &str, text: &str) {
            let mut f = File::options()
                .create(true)
                .append(true)
                .open(self.0.join(name))
                .unwrap();
            f.write_all(text.as_bytes()).unwrap();
        }
        fn rename(&self, a: &str, b: &str) {
            fs::rename(self.0.join(a), self.0.join(b)).unwrap();
        }
        fn pattern(&self, name: &str) -> Pattern {
            Pattern::of(self.0.join(name).to_str().unwrap()).unwrap()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Lines with so many numbers, each long enough to tell files apart.
    fn lines(from: usize, to: usize) -> String {
        (from..to)
            .map(|n| format!("2027-01-01T10:00:00Z INFO line {n} {}\n", "x".repeat(30)))
            .collect()
    }

    /// The numbers of the lines that are read now, as if nothing came for a while.
    fn take(all: &mut Places, p: &Pattern) -> Vec<usize> {
        all.look(p, true, 1).unwrap();
        let mut got = Vec::new();
        for t in &mut all.files {
            t.still = Instant::now().checked_sub(QUIET);
            while let Some(piece) = t.read().unwrap() {
                let n = |r: &Record| {
                    r.doc["message"]
                        .as_str()
                        .unwrap()
                        .split(' ')
                        .nth(3)
                        .unwrap()
                        .parse::<usize>()
                        .unwrap()
                };
                got.extend(piece.docs.iter().map(n));
                t.done(piece);
            }
        }
        got
    }

    /// As after a new start: only what is kept in the file is known.
    fn anew(all: &Places) -> Places {
        serde_json::from_str(&serde_json::to_string(all).unwrap()).unwrap()
    }

    fn all(from: usize, to: usize) -> Vec<usize> {
        (from..to).collect()
    }

    #[test]
    fn a_file_that_gets_another_name() {
        for name in ["a.log", "*.log", ""] {
            let (f, mut t) = (Folder::new(), Places::default());
            f.add("a.log", &lines(0, 20));
            let p = f.pattern(name);
            assert_eq!(take(&mut t, &p), all(0, 20));
            assert_eq!(take(&mut t, &p), all(0, 0));
            f.add("a.log", &lines(20, 30));
            f.rename("a.log", "a.log.1");
            f.add("a.log", &lines(30, 50));
            assert_eq!(take(&mut t, &p), all(20, 50), "{name}");
            // (the program that writes may still have the old one open)
            f.add("a.log.1", &lines(50, 51));
            f.rename("a.log.1", "a.log.2");
            f.rename("a.log", "a.log.1");
            f.add("a.log", &lines(51, 60));
            assert_eq!(take(&mut t, &p), all(50, 60), "{name}");
            assert_eq!(take(&mut anew(&t), &p), all(0, 0), "{name}");
        }
    }

    #[test]
    fn while_nobody_was_looking() {
        for name in ["a.log", ""] {
            let (f, mut t) = (Folder::new(), Places::default());
            f.add("a.log.1", &lines(900, 910));
            std::thread::sleep(Duration::from_millis(15));
            f.add("a.log", &lines(0, 10));
            let p = f.pattern(name);
            take(&mut t, &p);
            f.add("a.log", &lines(10, 12));
            f.rename("a.log.1", "a.log.3");
            f.rename("a.log", "a.log.2");
            std::thread::sleep(Duration::from_millis(15));
            f.add("a.log.1", &lines(12, 20));
            f.add("a.log", &lines(20, 25));
            let mut got = take(&mut anew(&t), &p);
            got.sort_unstable();
            assert_eq!(got, all(10, 25), "{name}");
        }
    }

    #[test]
    fn a_file_that_is_copied_and_emptied() {
        for name in ["a.log", ""] {
            let (f, mut t) = (Folder::new(), Places::default());
            f.add("a.log", &lines(0, 20));
            let p = f.pattern(name);
            take(&mut t, &p);
            f.add("a.log", &lines(20, 22));
            // a copy that is half done is no new file
            fs::write(f.0.join("a.log.1"), &lines(0, 20)[..700]).unwrap();
            assert_eq!(take(&mut t, &p), all(20, 22), "{name}");
            f.add("a.log", &lines(22, 24));
            fs::copy(f.0.join("a.log"), f.0.join("a.log.1")).unwrap();
            File::create(f.0.join("a.log")).unwrap();
            f.add("a.log", &lines(24, 60));
            let mut got = take(&mut t, &p);
            got.sort_unstable();
            assert_eq!(got, all(22, 60), "{name}");
            assert_eq!(take(&mut anew(&t), &p), all(0, 0), "{name}");
        }
    }

    /// Each start of a program writes the same first lines into a file of its own.
    #[test]
    fn files_that_begin_alike() {
        for name in ["*.log", ""] {
            let (f, mut t) = (Folder::new(), Places::default());
            let p = f.pattern(name);
            f.add("1.log", &lines(0, 10));
            assert_eq!(take(&mut t, &p), all(0, 10));
            // (so far it may be a copy)
            f.add("2.log", &lines(0, 10));
            assert_eq!(take(&mut t, &p), all(0, 0), "{name}");
            f.add("2.log", &lines(10, 11));
            assert_eq!(take(&mut t, &p), all(0, 11), "{name}");
            f.add("3.log", &lines(0, 15));
            assert_eq!(take(&mut t, &p), all(0, 15), "{name}");
            f.add("1.log", &lines(20, 21));
            f.add("2.log", &lines(30, 31));
            let mut got = take(&mut anew(&t), &p);
            got.sort_unstable();
            assert_eq!(got, [20, 30], "{name}");
            assert_eq!(t.files.len(), 3);
        }
    }

    /// A copy has what was written since the last look, too.
    #[test]
    fn a_copy_of_a_file_that_goes_on() {
        let (f, mut t) = (Folder::new(), Places::default());
        let p = f.pattern("");
        f.add("a.log", &lines(0, 10));
        take(&mut t, &p);
        f.add("a.log", &lines(10, 20));
        fs::copy(f.0.join("a.log"), f.0.join("a.log.1")).unwrap();
        f.add("a.log", &lines(20, 21));
        assert_eq!(take(&mut t, &p), all(10, 21));
        File::create(f.0.join("a.log")).unwrap();
        f.add("a.log", &lines(21, 22));
        assert_eq!(take(&mut t, &p), [21]);
        assert_eq!(t.files.len(), 2);
    }

    /// The program was killed, and what is kept on the disk is older than what was sent.
    #[test]
    fn a_place_that_is_out_of_date() {
        for name in ["a.log", ""] {
            let (f, mut t) = (Folder::new(), Places::default());
            f.add("a.log", &lines(0, 20));
            let p = f.pattern(name);
            t.look(&p, true, 1).unwrap();
            let token = t.files[0].token.clone();
            let mut old = anew(&t);
            take(&mut t, &p);
            fs::copy(f.0.join("a.log"), f.0.join("a.log.1")).unwrap();
            File::create(f.0.join("a.log")).unwrap();
            f.add("a.log", &lines(20, 60));
            let mut got = take(&mut old, &p);
            got.sort_unstable();
            // (the first 20 once more, and under the names they have)
            assert_eq!(got, all(0, 60), "{name}");
            let copy = old.files.iter().find(|t| t.path.ends_with("a.log.1")).unwrap();
            assert_eq!(copy.token, token, "{name}");
            // emptied after it was looked at, and before it was read
            let mut new = Places::default();
            new.look(&f.pattern("a.log"), true, 1).unwrap();
            fs::write(f.0.join("a.log"), lines(70, 120)).unwrap();
            assert!(new.files[0].read().unwrap().is_none());
        }
    }

    #[test]
    fn a_file_that_is_written_anew() {
        let (f, mut t) = (Folder::new(), Places::default());
        let p = f.pattern("a.log");
        assert_eq!(take(&mut t, &p), all(0, 0));
        f.add("a.log", &lines(0, 20));
        assert_eq!(take(&mut t, &p), all(0, 20));
        // an editor makes another file with the old text in it
        fs::write(f.0.join("new"), lines(0, 21)).unwrap();
        f.rename("new", "a.log");
        assert_eq!(take(&mut t, &p), all(20, 21));
        // and this one has nothing in common with it
        fs::write(f.0.join("a.log"), lines(100, 150)).unwrap();
        assert_eq!(take(&mut t, &p), all(100, 150));
        fs::remove_file(f.0.join("a.log")).unwrap();
        assert_eq!(take(&mut t, &p), all(0, 0));
        f.add("a.log", &lines(200, 201));
        assert_eq!(take(&mut t, &p), all(200, 201));
    }

    #[test]
    fn names_that_change_before_the_first_look_inside() {
        for name in ["a.log", ""] {
            let (f, mut t) = (Folder::new(), Places::default());
            f.add("a.log", &lines(0, 10));
            let p = f.pattern(name);
            t.look(&p, true, 1).unwrap();
            f.rename("a.log", "a.log.1");
            f.add("a.log", &lines(10, 20));
            // (the name belongs to another file now)
            assert!(t.files[0].read().unwrap().is_none());
            t.look(&p, true, 1).unwrap();
            f.rename("a.log.1", "a.log.2");
            f.rename("a.log", "a.log.1");
            assert!(t.files.iter_mut().all(|t| t.read().unwrap().is_none()));
            // as if the folder had been read in the middle of it
            f.rename("a.log.2", ".x");
            f.rename("a.log.1", ".y");
            t.look(&p, true, 2).unwrap();
            f.rename(".x", "a.log.2");
            f.rename(".y", "a.log.1");
            let mut got = take(&mut t, &p);
            got.sort_unstable();
            assert_eq!(got, all(0, 20), "{name}");
        }
    }

    #[test]
    fn only_what_comes_from_now_on() {
        let (f, mut t) = (Folder::new(), Places::default());
        f.add("a.log", &lines(0, 20));
        let p = f.pattern("*.log");
        t.look(&p, false, 1).unwrap();
        assert_eq!(take(&mut t, &p), all(0, 0));
        f.add("a.log", &lines(20, 21));
        f.add("b.log", &lines(30, 31));
        assert_eq!(take(&mut t, &p), [20, 30]);
        t.files.iter_mut().for_each(Place::again);
        assert_eq!(take(&mut t, &p).len(), 22);
    }

    #[test]
    fn a_line_that_is_not_finished_belongs_to_what_comes() {
        for before in [lines(0, 20), String::new()] {
            let (f, mut t) = (Folder::new(), Places::default());
            f.add("a.log", &(before + "2027-01-01T10:00:00Z INFO line 2"));
            let p = f.pattern("*.log");
            assert_eq!(take_new(&mut t, &p), [0; 0]);
            f.add("a.log", &format!("0 x\n{}", lines(21, 22)));
            assert_eq!(take_new(&mut t, &p), [20, 21]);
        }
    }

    fn take_new(t: &mut Places, p: &Pattern) -> Vec<usize> {
        t.look(p, false, 1).unwrap();
        take(t, p)
    }

    #[test]
    fn files_that_are_gone_are_not_remembered_without_end() {
        let (f, mut t) = (Folder::new(), Places::default());
        f.add("a.log", &lines(0, 1));
        let p = f.pattern("*.log");
        t.look(&p, true, 1).unwrap();
        for n in 0..3 * MOST {
            let mut gone = t.files[0].clone();
            (gone.gone, gone.seen) = (true, n as i64);
            (gone.id, gone.path) = (format!("x{n}"), f.0.join(format!("x{n}.log")));
            t.files.push(gone);
        }
        t.look(&p, true, 3 * MOST as i64).unwrap();
        let gone: Vec<i64> = t.files.iter().filter(|t| t.gone).map(|t| t.seen).collect();
        assert_eq!((gone.len(), gone[0], t.there().count()), (MOST, 2 * MOST as i64, 1));
    }

    #[test]
    fn long_lines_and_what_is_no_text() {
        let (f, mut t) = (Folder::new(), Places::default());
        f.add(
            "a.log",
            &format!("{}\n{}\nend\n", "a".repeat(2 << 20), "b".repeat(9 << 20)),
        );
        f.add("b.log", "\0\u{1}\u{2}");
        f.add("c.log.gz", "x");
        f.add(".hidden", "x");
        let p = f.pattern("");
        t.look(&p, true, 1).unwrap();
        assert_eq!(t.files.len(), 2);
        let mut bytes = 0;
        for t in &mut t.files {
            t.still = Instant::now().checked_sub(LAST);
            while let Some(piece) = t.read().unwrap() {
                bytes += piece
                    .docs
                    .iter()
                    .map(|r| r.doc["message"].as_str().unwrap().len())
                    .sum::<usize>();
                t.done(piece);
            }
        }
        assert_eq!(bytes, (11 << 20) + 3);
        assert_eq!(t.files.iter().filter(|t| t.note == "This is no text").count(), 1);
    }

    /// A program that does not add to the end of its file goes on at its old place when the file is emptied.
    #[test]
    fn a_hole_in_front_of_the_text() {
        let (f, mut t) = (Folder::new(), Places::default());
        let p = f.pattern("*.log");
        let text = lines(0, 20);
        f.add("a.log", &text);
        assert_eq!(take(&mut t, &p), all(0, 20));
        fs::copy(f.0.join("a.log"), f.0.join("a.log.1")).unwrap();
        let file = File::options().write(true).open(f.0.join("a.log")).unwrap();
        file.set_len(0).unwrap();
        // (so far there is nothing but the hole, and it may be a file that was made this long before it is used)
        file.set_len(3 << 20).unwrap();
        assert_eq!(take(&mut t, &p), all(0, 0));
        f.add("a.log", &lines(20, 30));
        assert_eq!(take(&mut t, &p), all(20, 30));
        f.add("a.log", &lines(30, 31));
        assert_eq!(take(&mut anew(&t), &p), [30]);
        assert!(t.files.iter().all(|t| t.said().is_empty()));
    }

    #[test]
    fn followed_no_longer_and_then_again() {
        for from_start in [true, false] {
            let (f, mut t) = (Folder::new(), Places::default());
            let p = f.pattern("*.log");
            f.add("a.log", &lines(0, 20));
            assert_eq!(take(&mut t, &p), all(0, 20));
            let token = t.files[0].token.clone();
            f.add("a.log", &lines(20, 25));
            f.add("b.log", &lines(40, 45));
            t.left = Some(1);
            let mut t = anew(&t);
            t.back(from_start);
            t.look(&p, from_start, 1).unwrap();
            let mut got = take(&mut t, &p);
            got.sort_unstable();
            let wanted = [all(0, 25), all(40, 45)].concat();
            assert_eq!(got, if from_start { wanted } else { vec![] });
            f.add("a.log", &lines(25, 26));
            assert_eq!(take(&mut t, &p), [25]);
            assert!(t.files.iter().any(|t| t.token == token) && t.left.is_none());
        }
    }

    #[cfg(unix)]
    #[test]
    fn links_are_followed_where_their_maker_may_read() {
        let (f, mut t) = (Folder::new(), Places::default());
        let other = Folder::new();
        other.add("x", &lines(0, 5));
        std::os::unix::fs::symlink(other.0.join("x"), f.0.join("a.log")).unwrap();
        std::os::unix::fs::symlink(other.0.join("none"), f.0.join("b.log")).unwrap();
        // (made by this user: as kubernetes does it with /var/log/containers)
        let p = f.pattern("*.log");
        assert_eq!(take(&mut t, &p), all(0, 5));
        assert_eq!(t.look(&p, true, 1).unwrap().links, 0);
        for (link, file, me, yes) in [
            (0, 5, 7, true),
            (7, 5, 7, true),
            (5, 5, 7, true),
            (6, 5, 7, false),
            (6, 0, 0, false),
        ] {
            assert_eq!(trusts(link, file, me), yes, "{link} {file} {me}");
        }
    }

    #[test]
    fn letters_that_are_no_utf8_are_told() {
        let (f, mut t) = (Folder::new(), Places::default());
        fs::write(f.0.join("a.log"), b"\xcf\xf0\xe8\n").unwrap();
        let p = f.pattern("a.log");
        t.look(&p, true, 1).unwrap();
        t.files[0].still = Instant::now().checked_sub(LAST);
        let piece = t.files[0].read().unwrap().unwrap();
        t.files[0].done(piece);
        assert!(t.files[0].said().contains("UTF-8"));
    }

    #[test]
    fn names_with_stars() {
        for (p, n, fits) in [
            ("*.log", "a.log", true),
            ("*.log", "a.log.1", false),
            ("a*b?c", "axxbbyc", true),
            ("*", "", true),
            ("a?", "a", false),
        ] {
            assert_eq!(wild(p, n), fits, "{p} {n}");
        }
        assert!(Pattern::of("logs/a.log").is_err());
        assert!(Pattern::of("/x/a.log.gz").is_err());
        assert!(Pattern::of("/*/a.log").is_err());
        assert!(Pattern::of("~/a.log").unwrap().folder.is_absolute());
    }
}
