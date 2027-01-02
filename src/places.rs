//! Which files are followed, and how far each of them was read: also when it gets another name, is copied and emptied, or is
//! written anew.
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

use crate::{
    found::{self, Folder, Found, open},
    lines::{End, Lines, Record, moment, number},
};

/// What is read at once, and the longest line.
pub const PIECE: usize = 1 << 20;
const LONG: usize = 4 << 20;
/// So much before the place tells whether it is the same file.
const MARK: u64 = 1024;
/// A file with less than this is known again only by its name: too many begin like it.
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
/// So many zeros inside of a text are a hole, as a computer leaves it that lost its power. In front of a text all are one: a
/// program went on at its old place in a file that was emptied.
const HOLE: usize = 8;
/// And it is remembered for a week.
const REMEMBERED: i64 = 7 * 86_400_000;
const PACKED: [&str; 9] = ["gz", "zip", "bz2", "xz", "zst", "lz4", "7z", "tgz", "br"];

/// A copy of a file, with nothing in it that the file did not have.
#[derive(Serialize, Deserialize, Clone, Debug)]
struct Copy {
    id: String,
    /// So much was in it, and what stood before its end. The system gives the number of a file that was deleted to the next one.
    len: u64,
    mark: u64,
    #[serde(skip)]
    changed: i64,
}

impl Copy {
    fn of(f: &Found) -> Option<Self> {
        Some(Self {
            id: f.id.clone(),
            len: f.len,
            mark: open(&f.path, &f.id)
                .and_then(|mut file| mark_of(&mut file, f.len))
                .ok()?,
            changed: f.changed,
        })
    }

    fn is(&self, f: &Found) -> bool {
        let same = || open(&f.path, &f.id).and_then(|mut file| mark_of(&mut file, self.len));
        self.id == f.id
            && ((self.len, self.changed) == (f.len, f.changed)
                || f.len >= self.len && same().is_ok_and(|m| m == self.mark))
    }
}

/// How far a file was read.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Place {
    #[serde(with = "found::as_text")]
    pub path: PathBuf,
    /// Where the file itself is, when that is a link to it. Empty: it is none.
    #[serde(default, with = "found::as_text")]
    real: PathBuf,
    /// Whom it belongs to.
    #[serde(default)]
    owner: u32,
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
    /// A number for its first ENOUGH bytes, once it has them.
    #[serde(default)]
    begin: u64,
    /// When the file was there the last time.
    seen: i64,
    /// Since when it is known to be gone: nobody may have looked for a long time before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    missed: Option<i64>,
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
    /// What the lines before the place say of those after it: without it these would be other documents after a new start.
    #[serde(default)]
    lines: Lines,
    #[serde(skip)]
    gone: bool,
    /// The name it had when it was found, if that one fits and the one it has now does not.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    root: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    twins: Vec<Copy>,
    /// What is in the file now is left out: only what comes is read.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    skip: bool,
    /// Where it ended when it was to be left out, and could not be read yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    until: Option<u64>,
    /// It is read from its beginning once it is found: what is known of it is needed for that.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    anew: bool,
    /// The file is known to have nothing but zeros up to here.
    #[serde(skip)]
    zeros: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Places {
    /// The files were looked at before: what appears from now on is read from its beginning.
    started: bool,
    /// The one file that is followed was not there so far: all of it is new when it comes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    awaited: bool,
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
    /// A number for where the database is, when that is known.
    #[serde(default)]
    pub home: u64,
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

/// Whether a file is followed already, under a name it had a moment ago.
fn followed(all: &[Place], f: &Found) -> bool {
    cfg!(unix) && all.iter().any(|t| !t.gone && t.id == f.id)
}

/// The place of a file that was gone and is there again, whatever the system calls it now.
fn back<'a>(all: &'a mut [Place], f: &Found) -> Option<&'a mut Place> {
    if f.len < ENOUGH || all.iter().all(|t| !t.gone) {
        return None;
    }
    let mut head = Vec::new();
    let file = open(&f.path, &f.id).ok()?;
    file.take(MARK).read_to_end(&mut head).ok()?;
    let begins = |t: &Place| {
        head.get(..t.head.0 as usize)
            .is_some_and(|b| b.is_empty() || number(b) == t.head.1)
    };
    all.iter_mut()
        .filter(|t| t.gone && t.sure())
        .find(|t| begins(t) && t.goes_on_in(f))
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
            let files = match Found::of(&path) {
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
    fn list(&self, mut wanted: impl FnMut(&str) -> bool) -> Result<(Vec<Found>, usize), String> {
        let wrong = |e: io::Error| format!("{}: {}", self.folder.display(), told(&e));
        let (mut all, mut links) = (Vec::new(), 0);
        let folder = Folder::of(&self.folder).map_err(wrong)?;
        for entry in fs::read_dir(&self.folder).map_err(wrong)? {
            let name = entry.map_err(wrong)?.file_name();
            if !wanted(&name.to_string_lossy()) {
                continue;
            }
            match folder.find(&name) {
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

/// The same path, written in one way: whole, and without what makes no difference.
pub fn tidy(text: &str) -> String {
    full(text).map_or_else(
        |_| text.into(),
        |path| path.components().collect::<PathBuf>().to_string_lossy().into(),
    )
}

/// Whether this is how a text begins, also one with holes in it. `zeros`: how many are in front of it.
fn is_text(zeros: usize, head: &[u8]) -> bool {
    // (a hole is long. After a few zeros it is only a text when nothing else in it says that it is none)
    let odd = |b: &u8| matches!(b, 1..=8 | 14..=26 | 28..=31);
    if (1..HOLE).contains(&zeros) && head.iter().any(odd) {
        return false;
    }
    if !head.contains(&0) {
        return true;
    }
    let runs: Vec<&[u8]> = head.chunk_by(|a, b| (*a == 0) == (*b == 0)).collect();
    let last = runs.len() - 1;
    runs.iter().enumerate().all(|(i, run)| match run[0] {
        0 => run.len() >= HOLE || i == last,
        _ => std::str::from_utf8(run).map_or_else(|e| e.error_len().is_none() && i == last, |_| true),
    })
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
            real: f.real.clone().unwrap_or_default(),
            owner: f.owner,
            id: f.id.clone(),
            token: token(),
            offset,
            mark: 0,
            head: (0, 0),
            begin: 0,
            seen: 0,
            missed: None,
            note: String::new(),
            trouble: String::new(),
            len: f.len,
            changed: f.changed,
            still: Some(Instant::now()),
            lines: Lines::default(),
            gone: false,
            root: String::new(),
            twins: Vec::new(),
            skip: false,
            until: None,
            anew: false,
            zeros: 0,
        }
    }

    /// From here on only what comes. A line that is not finished yet belongs to that.
    fn at_end(&mut self) {
        let end = self.until.map_or(self.len, |n| n.min(self.len));
        self.again();
        let found = open(&self.path, &self.id).and_then(|mut f| {
            let at = last_line(&mut f, end)?;
            Ok((at, mark_of(&mut f, at)?))
        });
        match found {
            Ok(at) => {
                ((self.offset, self.mark), self.skip, self.until) = (at, false, None);
                self.trouble.clear();
            }
            // (it is tried again with the next look, and what came in the meantime is not left out)
            Err(e) => (self.skip, self.until, self.trouble) = (true, Some(end), told(&e)),
        }
    }

    /// Goes over zeros the file begins with, when something comes after them. False when nothing does so far.
    fn over_zeros(&mut self, file: &mut File) -> io::Result<bool> {
        let mut begin = [0];
        file.seek(SeekFrom::Start(0))?;
        if file.read(&mut begin)? == 0 || begin != [0] {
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
        open(&f.path, &f.id)
            .and_then(|mut file| mark_of(&mut file, at))
            .map_or(self.id == f.id && self.path == f.path, |m| m == mark)
    }

    /// Enough is known of it to find it under any name.
    fn sure(&self) -> bool {
        self.offset.max(self.head.0) >= ENOUGH
    }

    /// The name of the file itself, and the folder it is in.
    fn itself(&self) -> &Path {
        if self.real.as_os_str().is_empty() {
            &self.path
        } else {
            &self.real
        }
    }

    /// Whether `f` may be this one by its name, when there is too little in it to tell.
    fn related(&self, f: &Found) -> bool {
        f.path == self.path || turned(&found::name(self.itself()), &f.name()).is_some()
    }

    /// The name files of this kind have while they are written.
    fn first_name(&self) -> String {
        match self.root.as_str() {
            "" => found::name(self.itself()),
            root => root.into(),
        }
    }

    /// Whether `f` had the name of this one after it: gives that name. `ways`: how files that are packed by now were named.
    fn before(&self, f: &Found, ways: &HashSet<String>) -> Option<String> {
        let (here, there) = (self.itself().parent(), f.path.parent());
        let root = self.first_name();
        let as_this = way(&root, &f.name())?;
        let after = match (self.gone, self.root.is_empty()) {
            // it was packed or deleted before anyone looked
            (true, true) => f.changed > self.seen && (as_this.starts_with('>') || ways.contains(&as_this)),
            (false, false) => f.changed > self.changed && way(&root, &found::name(&self.path)) == Some(as_this),
            _ => false,
        };
        (after && here == there).then_some(root)
    }

    /// Notes how the file begins, before anything of it is sent. True when this is new.
    fn begins(&mut self) -> bool {
        let n = self.len.min(MARK);
        let more = self.offset == 0 && n > self.head.0;
        let first = self.begin == 0 && n >= ENOUGH;
        if !(more || first) {
            return false;
        }
        let Ok(mut file) = open(&self.path, &self.id) else {
            return false;
        };
        if let (true, Ok(mark)) = (more, mark_of(&mut file, n)) {
            self.head = (n, mark);
        }
        if let (true, Ok(mark)) = (first, mark_of(&mut file, ENOUGH)) {
            self.begin = mark;
        }
        true
    }

    /// Whether `f` is a copy of this file that is being made, or was: then this one is emptied in a moment, and is found again in
    /// the copy. A file with more in it than this one has is none, however it begins.
    fn copied_to(&self, f: &Found) -> bool {
        if f.len == 0 || f.len < ENOUGH && !self.related(f) || f.id == self.id && f.path == self.path {
            return false;
        }
        // (as it is now: when `f` was looked at a moment ago, it could not have more)
        match Found::of(&self.path) {
            Ok(Some(now)) if now.id == self.id && now.len >= self.len => {
                let of = |x: &Found| open(&x.path, &x.id).and_then(|mut file| mark_of(&mut file, f.len));
                f.len <= now.len && matches!((of(f), of(&now)), (Ok(a), Ok(b)) if a == b)
            }
            // (it was emptied or got another name since the folder was read: the next look knows which is which)
            _ => (self.sure() || self.related(f)) && self.goes_on_in(f),
        }
    }

    /// The same file was changed in what was read already: shortened, or with a line less. What is still in its old place keeps
    /// its name, and is not there twice.
    fn changed_in(&mut self, f: &Found) -> bool {
        let Ok(mut file) = open(&f.path, &f.id) else {
            return false;
        };
        if self.begin != 0 && f.len >= ENOUGH && mark_of(&mut file, ENOUGH).is_ok_and(|m| m == self.begin) {
            self.again();
            return true;
        }
        // or its beginning was taken away: then what was read last is near its end now
        let end = (self.offset >= MARK && f.len >= MARK).then(|| after(&mut file, f.len, self.mark).ok());
        let Some(at) = end.flatten().flatten() else {
            return false;
        };
        let mark = self.mark;
        self.again();
        // (each line has another place now, and may be like one that was there before)
        (self.token, self.offset, self.mark, self.begin) = (token(), at, mark, 0);
        true
    }

    fn now_in(&mut self, f: &Found, now: i64) {
        if self.still.is_none() || self.len != f.len || self.changed != f.changed {
            self.still = Some(Instant::now());
        }
        // (what was no text may have been the beginning of one)
        if f.len != self.len {
            self.note.clear();
        }
        (self.path, self.id) = (f.path.clone(), f.id.clone());
        (self.real, self.owner) = (f.real.clone().unwrap_or_default(), f.owner);
        (self.len, self.changed, self.seen, self.gone) = (f.len, f.changed, now, false);
        self.missed = None;
    }

    pub fn left(&self) -> u64 {
        if self.gone || self.skip || !self.note.is_empty() {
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
        let mut file = match open(&self.path, &self.id) {
            // (the next look finds it, or it is gone)
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            f => f.map_err(wrong)?,
        };
        let first = self.offset == 0;
        if first {
            if !self.over_zeros(&mut file).map_err(wrong)? {
                return Ok(None);
            }
            let mut head = Vec::new();
            file.seek(SeekFrom::Start(self.offset)).map_err(wrong)?;
            (&mut file).take(MARK).read_to_end(&mut head).map_err(wrong)?;
            if !is_text(self.offset as usize, &head) {
                (self.offset, self.mark) = (0, 0);
                self.note = "This is no text".into();
                return Ok(None);
            }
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

/// What a program put into the name of a file when it began a new one: "a.log" became "a.log.2", "a.log-20270101" or
/// "a.2027-01-01.log". Nothing but a number or a time, or else it is another file.
fn turned<'a>(root: &str, name: &'a str) -> Option<&'a str> {
    let more = name.len().checked_sub(root.len()).filter(|n| *n > 0)?;
    let at = (0..=root.len()).rev().find(|at| {
        root.is_char_boundary(*at)
            && name.is_char_boundary(*at + more)
            && name.as_bytes()[..*at] == root.as_bytes()[..*at]
            && name.as_bytes()[*at + more..] == root.as_bytes()[*at..]
    })?;
    let put = &name[at..at + more];
    let time = |c: char| c.is_ascii_digit() || "-_.:TZ".contains(c);
    (put.contains(|c: char| c.is_ascii_digit()) && put.chars().all(time)).then_some(put)
}

/// How a file was named anew: the same for "a.log.1" and "a.log.12", and another one for "a.1.log".
fn way(root: &str, name: &str) -> Option<String> {
    let put = turned(root, name)?;
    let mut way = String::from(if name.starts_with(root) { ">" } else { "" });
    for c in put.chars().map(|c| if c.is_ascii_digit() { '0' } else { c }) {
        if c != '0' || !way.ends_with('0') {
            way.push(c);
        }
    }
    Some(way)
}

/// Where what was read last ends, in the last piece of a file.
fn after(file: &mut File, len: u64, mark: u64) -> io::Result<Option<u64>> {
    let from = len.saturating_sub(PIECE as u64);
    let mut bytes = Vec::new();
    file.seek(SeekFrom::Start(from))?;
    file.take(len - from).read_to_end(&mut bytes)?;
    let ends = (0..bytes.len())
        .rev()
        .filter(|i| bytes[*i] == b'\n')
        .map(|i| i + 1)
        .take_while(|n| *n >= MARK as usize);
    Ok(ends
        .into_iter()
        .find(|n| number(&bytes[n - MARK as usize..*n]) == mark)
        .map(|n| from + n as u64))
}

fn token() -> String {
    crate::random()[..20].into()
}

impl Places {
    /// Looks at what is there now.
    pub fn look(&mut self, p: &Pattern, from_start: bool, now: i64) -> Result<Look, String> {
        let Seen { mut files, more, links } = p.files()?;
        let fitting = files.len();
        // (what is no file yet may be a folder by the time it comes: then what is in it was there before)
        let single = p.single().is_some();
        let missing = single && files.is_empty() && !self.started;
        // files that had a name that fits are read to their end
        for t in self.files.iter().filter(|t| !t.root.is_empty() && !t.gone) {
            if let Ok(Some(f)) = Found::of(&t.path)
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
        let mut ways = HashSet::new();
        if self.search.is_some_and(|until| now < until) && !self.files.is_empty() {
            ways = self.search(p, &mut files)?;
            taken.resize(files.len(), false);
        }
        for i in lost {
            let t = &mut self.files[i];
            let same = (0..files.len()).filter(|n| files[*n].id == t.id);
            let copies = (0..files.len()).filter(|n| {
                let f = &files[*n];
                // (whoever made a link to one file did not choose what is beside it)
                f.id != t.id && (t.sure() || t.related(f)) && (f.path.parent() == Some(&p.folder) || f.owner == t.owner)
            });
            let found = same.chain(copies).find(|n| !taken[*n] && t.goes_on_in(&files[*n]));
            let found = found.or_else(|| {
                let n = (0..fitting).find(|n| files[*n].path == t.path)?;
                (!taken[n] && t.changed_in(&files[n])).then_some(n)
            });
            let Some(n) = found else {
                t.gone = true;
                t.missed.get_or_insert(now);
                continue;
            };
            taken[n] = true;
            if n < fitting {
                t.root.clear();
            } else if t.root.is_empty() {
                t.root = found::name(t.itself());
            }
            t.now_in(&files[n], now);
        }
        for t in self.files.iter_mut().filter(|t| !t.gone) {
            if std::mem::take(&mut t.anew) {
                t.again();
            }
            if t.skip {
                t.at_end();
            }
        }
        let mut new = Vec::new();
        for (n, f) in files.iter().enumerate() {
            if taken[n] || followed(&self.files, f) {
                continue;
            }
            let mut root = String::new();
            if n >= fitting {
                // "a.log" became "a.log.2", and this "a.log.1" is newer: it had the name in between
                match self.files.iter().find_map(|t| t.before(f, &ways)) {
                    Some(name) => root = name,
                    None => continue,
                }
            }
            // (a copy that was made while this one was still read: it has less in it than is known, also when this one is gone)
            let copy = |t: &Place| f.len <= t.offset && t.twins.iter().any(|c| c.is(f)) || !t.gone && t.copied_to(f);
            if let Some(t) = self.files.iter_mut().find(|t| copy(t)) {
                if t.gone {
                    // (it is known for as long as the copy is there)
                    t.missed = Some(now);
                }
                t.twins.retain(|c| c.id != f.id);
                t.twins.extend(Copy::of(f));
                t.twins.drain(..t.twins.len().saturating_sub(COPIES));
                continue;
            }
            // one that was away: a disk, or a folder of another computer
            if let Some(t) = back(&mut self.files, f) {
                t.root = root;
                t.now_in(f, now);
                if std::mem::take(&mut t.anew) {
                    t.again();
                }
                if t.skip {
                    t.at_end();
                }
                continue;
            }
            let young = f.len < ENOUGH && (0..YOUNG).contains(&(now - f.changed));
            if young
                && self
                    .files
                    .iter()
                    .any(|t| !t.gone && (t.sure() || t.offset > 0 && t.related(f)))
            {
                continue;
            }
            let mut t = Place::new(f, 0);
            t.root = root;
            if !self.started && !from_start && !(self.awaited && single) {
                t.at_end();
            }
            t.now_in(f, now);
            new.push(t);
        }
        let mut came = !new.is_empty() || !self.started && !(missing && self.awaited);
        // (the oldest first, as they were written)
        new.sort_by_key(|t| t.changed);
        self.files.extend(new);
        for t in self.files.iter_mut().filter(|t| !t.gone) {
            came |= t.begins();
        }
        (self.started, self.awaited) = (!missing, missing);
        self.files
            .retain(|t| !t.gone || now - t.missed.unwrap_or(t.seen) < REMEMBERED);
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

    /// Adds what else is in the folder, and in those the files of links are in. Gives how packed ones there were named anew.
    fn search(&self, p: &Pattern, files: &mut Vec<Found>) -> Result<HashSet<String>, String> {
        let mut known: HashSet<PathBuf> = files.iter().map(|f| f.path.clone()).collect();
        let mut numbers: HashSet<String> = files.iter().map(|f| f.id.clone()).collect();
        // (a link may lead to another file by now, and the one it led to is still where it was)
        let real = files.iter().filter_map(|f| f.real.as_deref());
        let itself = self.files.iter().map(Place::itself);
        let mut folders: Vec<PathBuf> = real.chain(itself).filter_map(|f| Some(f.parent()?.into())).collect();
        folders.sort();
        folders.dedup();
        folders.retain(|f| *f != p.folder);
        let roots: HashSet<String> = self.files.iter().map(Place::first_name).collect();
        let mut ways = HashSet::new();
        for (i, folder) in std::iter::once(p.folder.clone()).chain(folders).enumerate() {
            let p = Pattern { folder, name: None };
            let wanted = |name: &str| {
                if let Some((name, _)) = name.rsplit_once('.').filter(|_| packed(name)) {
                    ways.extend(roots.iter().filter_map(|root| way(root, name)));
                    return false;
                }
                // (in the other folders only what has to do with these files)
                i == 0 || roots.iter().any(|root| root == name || turned(root, name).is_some())
            };
            let found = match p.list(wanted) {
                Ok((found, _)) => found,
                Err(e) if i == 0 => return Err(e),
                Err(_) => continue,
            };
            for f in found {
                if !known.contains(&f.path) && !(cfg!(unix) && numbers.contains(&f.id)) {
                    known.insert(f.path.clone());
                    numbers.insert(f.id.clone());
                    files.push(f);
                }
            }
        }
        Ok(ways)
    }

    /// Everything from the beginning. Files that are gone are forgotten.
    pub fn again(&mut self) {
        self.files.retain(|t| !t.gone);
        self.files.iter_mut().for_each(|t| t.anew = true);
        (self.written, self.failed, self.lost) = (0, 0, false);
    }

    /// Someone follows these files again.
    pub fn back(&mut self, from_start: bool) {
        self.left = None;
        if from_start {
            return self.again();
        }
        (self.started, self.awaited) = (false, false);
        self.files
            .iter_mut()
            .for_each(|t| (t.skip, t.until, t.anew) = (true, None, false));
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
            let read = open(&f.path, &f.id).and_then(|x| x.take(64 << 10).read_to_end(&mut head));
            match read {
                Err(e) => note = told(&e),
                Ok(_) if head.iter().all(|b| *b == 0) => {
                    note = "This file begins with a hole, which is left out".into();
                }
                Ok(n) => {
                    let zeros = head.iter().take_while(|b| **b == 0).count();
                    head.drain(..zeros);
                    if !is_text(zeros, &head[..head.len().min(MARK as usize)]) {
                        note = "This is no text".into();
                        continue;
                    }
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
        take_at(all, p, 1)
    }

    fn take_at(all: &mut Places, p: &Pattern, now: i64) -> Vec<usize> {
        all.look(p, true, now).unwrap();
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
            // (it is copied and emptied in the meantime: the copy has the lines that are there already)
            fs::copy(f.0.join("a.log"), f.0.join("a.1.log")).unwrap();
            File::create(f.0.join("a.log")).unwrap();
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
            let copy = t.files.iter().find(|t| t.path.ends_with("a.1.log")).unwrap();
            assert!(copy.token == token && t.left.is_none());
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
    }

    /// The link keeps its name, and the file it leads to gets another one: what was not read of it is beside it.
    #[cfg(unix)]
    #[test]
    fn a_file_behind_a_link_gets_another_name() {
        for name in ["pod.log", "*.log"] {
            let (f, other, mut t) = (Folder::new(), Folder::new(), Places::default());
            other.add("0.log", &lines(0, 15));
            std::os::unix::fs::symlink(other.0.join("0.log"), f.0.join("pod.log")).unwrap();
            let p = f.pattern(name);
            assert_eq!(take(&mut t, &p), all(0, 15));
            other.add("0.log", &lines(15, 20));
            other.rename("0.log", "0.log.20270101-100000");
            std::thread::sleep(Duration::from_millis(15));
            other.add("0.log", &lines(20, 30));
            // (not theirs, however it is called)
            other.add("0.log-audit", &lines(70, 80));
            other.add("1.log", &lines(80, 90));
            assert_eq!(sorted(take(&mut t, &p)), all(15, 30), "{name}");
            // and twice while nobody was looking
            other.add("0.log", &lines(30, 35));
            other.rename("0.log", "0.log.20270102-100000");
            std::thread::sleep(Duration::from_millis(15));
            other.add("0.log.20270103-100000", &lines(35, 45));
            std::thread::sleep(Duration::from_millis(15));
            other.add("0.log", &lines(45, 50));
            let mut t = anew(&t);
            assert_eq!(sorted(take(&mut t, &p)), all(30, 50), "{name}");
            // a program that was started again writes into the next file, and the link leads there
            fs::remove_file(f.0.join("pod.log")).unwrap();
            other.add("0.log", &lines(50, 52));
            other.add("2.log", &lines(52, 55));
            std::os::unix::fs::symlink(other.0.join("2.log"), f.0.join("pod.log")).unwrap();
            assert_eq!(sorted(take(&mut t, &p)), all(50, 55), "{name}");
            assert_eq!(take(&mut anew(&t), &p), all(0, 0), "{name}");
        }
    }

    fn sorted(mut all: Vec<usize>) -> Vec<usize> {
        all.sort_unstable();
        all
    }

    #[test]
    fn a_name_with_the_day_in_the_middle() {
        let (f, mut t) = (Folder::new(), Places::default());
        let p = f.pattern("app.log");
        let wait = || std::thread::sleep(Duration::from_millis(15));
        f.add("app.1.log", &lines(900, 910));
        wait();
        f.add("app.log", &lines(0, 10));
        assert_eq!(take(&mut t, &p), all(0, 10));
        f.add("app.log", &lines(10, 12));
        f.rename("app.log", "app.2027-01-01.log");
        wait();
        f.add("app.2027-01-02.log", &lines(12, 20));
        f.add("app.log-audit", &lines(70, 80));
        f.add("app.2.log", &lines(80, 90));
        wait();
        f.add("app.log", &lines(20, 25));
        assert_eq!(sorted(take(&mut anew(&t), &p)), all(10, 25));
    }

    /// The file that was read is packed already, and the one after it is not.
    #[test]
    fn what_came_after_a_file_that_is_packed() {
        for (packed, next, other) in [
            ("a.log.2.gz", "a.log.1", "a.1.log"),
            ("a.2027-01-01.log.gz", "a.2027-01-02.log", "a.3.log"),
        ] {
            let (f, mut t) = (Folder::new(), Places::default());
            let p = f.pattern("a.log");
            f.add("a.log", &lines(0, 10));
            t.look(&p, true, now()).unwrap();
            take_at(&mut t, &p, now());
            std::thread::sleep(Duration::from_millis(15));
            fs::remove_file(f.0.join("a.log")).unwrap();
            f.add(packed, "x");
            f.add(next, &lines(10, 20));
            f.add(other, &lines(80, 90));
            f.add("a.log", &lines(20, 25));
            assert_eq!(sorted(take_at(&mut anew(&t), &p, now())), all(10, 25), "{next}");
        }
    }

    fn now() -> i64 {
        crate::alerts::now()
    }

    /// The system gives the number of a file that was deleted to the next one that is made.
    #[test]
    fn a_new_file_with_the_number_of_a_copy() {
        let (f, mut t) = (Folder::new(), Places::default());
        let p = f.pattern("*.log");
        f.add("a.log", &lines(0, 50));
        take(&mut t, &p);
        fs::copy(f.0.join("a.log"), f.0.join("a.1.log")).unwrap();
        assert_eq!(take(&mut t, &p), all(0, 0));
        assert_eq!(t.files[0].twins.len(), 1);
        // (written into the same file, as nobody can ask for a number)
        fs::write(f.0.join("a.1.log"), lines(60, 80)).unwrap();
        assert_eq!(take(&mut anew(&t), &p), all(60, 80));
        assert_eq!(take(&mut t, &p), all(60, 80));
    }

    const MINUTE: i64 = 60_000;
    const DAY: i64 = 1440 * MINUTE;

    #[test]
    fn a_file_that_was_away_for_long() {
        for name in ["a.log", "*.log"] {
            let (f, mut t) = (Folder::new(), Places::default());
            let p = f.pattern(name);
            f.add("a.log", &lines(0, 20));
            f.add("c.txt", &lines(0, 20));
            assert_eq!(take(&mut t, &p), all(0, 20));
            fs::remove_file(f.0.join("a.log")).unwrap();
            assert_eq!(take_at(&mut t, &p, 2), all(0, 0));
            // (after a start that comes a week later the disk may not be there yet)
            let mut t = anew(&t);
            assert_eq!(take_at(&mut t, &p, 9 * DAY), all(0, 0));
            assert_eq!(take_at(&mut t, &p, 9 * DAY + 5 * MINUTE), all(0, 0));
            // (another file with the same in it: a copy brought it back)
            f.rename("c.txt", "a.log");
            f.add("a.log", &lines(20, 22));
            assert_eq!(take_at(&mut t, &p, 9 * DAY + 6 * MINUTE), all(20, 22), "{name}");
            assert_eq!(t.files.len(), 1);
        }
    }

    /// The file is gone, and its copy stays: it is no new one after a week either.
    #[test]
    fn a_copy_without_its_file() {
        let (f, mut t) = (Folder::new(), Places::default());
        let p = f.pattern("*.log");
        f.add("a.log", &lines(0, 20));
        take(&mut t, &p);
        fs::copy(f.0.join("a.log"), f.0.join("keep.log")).unwrap();
        take(&mut t, &p);
        fs::remove_file(f.0.join("a.log")).unwrap();
        for day in 1..20 {
            assert_eq!(take_at(&mut t, &p, day * DAY), all(0, 0), "{day}");
            t = anew(&t);
        }
    }

    #[test]
    fn files_with_very_little_in_them() {
        let few = |from: usize, to: usize| (from..to).map(|n| format!("a b c {n}\n")).collect::<String>();
        for name in ["a.log", ""] {
            let (f, mut t) = (Folder::new(), Places::default());
            let p = f.pattern(name);
            f.add("a.log", &few(0, 3));
            assert_eq!(take_at(&mut t, &p, now()), all(0, 3));
            // an editor makes another file of it
            fs::write(f.0.join("x"), few(0, 4)).unwrap();
            f.rename("x", "a.log");
            assert_eq!(take_at(&mut t, &p, now()), [3], "{name}");
            // copied and emptied, with lines nobody has read so far
            f.add("a.log", &few(4, 6));
            fs::copy(f.0.join("a.log"), f.0.join("a.log.1")).unwrap();
            fs::write(f.0.join("a.log"), few(6, 7)).unwrap();
            let later = now() + YOUNG;
            assert_eq!(sorted(take_at(&mut t, &p, later)), all(4, 7), "{name}");
            assert_eq!(take_at(&mut anew(&t), &p, later), all(0, 0), "{name}");
            // a copy that stays beside it
            fs::copy(f.0.join("a.log"), f.0.join("a.log.2")).unwrap();
            assert_eq!(take_at(&mut t, &p, later + YOUNG), all(0, 0), "{name}");
        }
    }

    #[test]
    fn a_file_that_is_shortened() {
        let (f, mut t) = (Folder::new(), Places::default());
        let p = f.pattern("a.log");
        f.add("a.log", &lines(0, 40));
        take(&mut t, &p);
        let token = t.files[0].token.clone();
        // its last line is taken away: the others have the names they had
        fs::write(f.0.join("a.log"), lines(0, 39)).unwrap();
        assert_eq!(take(&mut t, &p), all(0, 39));
        assert_eq!(t.files[0].token, token);
        // its beginning is, and something came since
        fs::write(f.0.join("a.log"), lines(5, 42)).unwrap();
        assert_eq!(take(&mut anew(&t), &p), all(39, 42));
        assert_eq!(take(&mut t, &p), all(39, 42));
        assert_ne!(t.files[0].token, token);
    }

    #[test]
    fn names_a_program_makes() {
        for (root, name, put) in [
            ("a.log", "a.log.1", Some(".1")),
            ("a.log", "a.log-20270101", Some("-20270101")),
            ("a.log", "a.2027-01-01.log", Some("2027-01-01.")),
            ("0.log", "0.log.20270101-101500", Some(".20270101-101500")),
            ("a.log", "a.log-audit", None),
            ("a.log", "a.log", None),
            ("a.log", "b.log.1", None),
            ("a.log", "a.log.old", None),
            ("é.log", "é.1.log", Some("1.")),
        ] {
            assert_eq!(turned(root, name), put, "{name}");
        }
        assert_eq!(way("a.log", "a.log.9"), way("a.log", "a.log.10"));
        assert_ne!(way("a.log", "a.log.1"), way("a.log", "a.1.log"));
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

    /// The texts that are read now, as if nothing came for a while.
    fn texts(all: &mut Places, p: &Pattern, from_start: bool) -> Vec<String> {
        all.look(p, from_start, 1).unwrap();
        let mut got = Vec::new();
        for t in &mut all.files {
            t.still = Instant::now().checked_sub(QUIET);
            while let Some(piece) = t.read().unwrap() {
                got.extend(
                    piece
                        .docs
                        .iter()
                        .map(|r| r.doc["message"].as_str().unwrap().to_string()),
                );
                t.done(piece);
            }
        }
        got
    }

    #[test]
    fn zeros_are_no_end_of_a_text() {
        let (line, zeros) = ("2027-01-01T10:00:00Z a\n", |n| "\0".repeat(n));
        for (text, want) in [
            (format!("{}{line}{line}", zeros(40)), 2),
            (format!("{}{line}", zeros(1)), 1),
            (format!("{line}{}{line}", zeros(100)), 2),
            (format!("{line}{}", zeros(100)), 1),
        ] {
            let (f, mut t) = (Folder::new(), Places::default());
            f.add("a.log", &text);
            let got = texts(&mut t, &f.pattern("a.log"), true);
            assert_eq!((got.len(), t.files[0].note.as_str()), (want, ""), "{text:?}");
            assert!(got.iter().all(|m| m == "2027-01-01T10:00:00Z a"), "{got:?}");
        }
        // what is no text is looked at again when more comes, and stays none
        let (f, mut t) = (Folder::new(), Places::default());
        let p = f.pattern("a.log");
        f.add("a.log", "\0a\0b\0\n");
        for _ in 0..2 {
            assert!(texts(&mut t, &p, true).is_empty());
            assert_eq!(t.files[0].note, "This is no text");
            f.add("a.log", "\0c\0d\0\n");
        }
        assert!(is_text(0, "ж".as_bytes()) && is_text(0, &"жж".as_bytes()[..3]));
        assert!(!is_text(0, b"\x7fELF\x02\x01\x01\0\0\0\0\0\0\0\0\0\x03\0>\0"));
    }

    #[test]
    fn only_what_is_new_of_a_folder_that_comes_later() {
        let (f, mut t) = (Folder::new(), Places::default());
        let path = f.0.join("logs");
        let p = || Pattern::of(path.to_str().unwrap()).unwrap();
        for _ in 0..2 {
            assert!(texts(&mut t, &p(), false).is_empty());
            t = anew(&t);
        }
        // (and it is not written down each second that there is nothing)
        assert!(!t.look(&p(), false, 1).unwrap().came);
        fs::create_dir(f.0.join("new")).unwrap();
        f.add("new/a.log", "old 1\nold 2\n");
        f.rename("new", "logs");
        assert!(texts(&mut t, &p(), false).is_empty());
        f.add("logs/a.log", "new 1\n");
        f.add("logs/b.log", "new 2\n");
        let mut got = texts(&mut t, &p(), false);
        got.sort();
        assert_eq!(got, ["new 1", "new 2"]);
        // a single file that comes later is new as a whole
        let mut t = Places::default();
        let p = f.pattern("c.log");
        assert!(texts(&mut t, &p, false).is_empty());
        f.add("c.log", "new 3\n");
        assert_eq!(texts(&mut anew(&t), &p, false), ["new 3"]);
    }

    #[cfg(unix)]
    #[test]
    fn only_what_is_new_of_a_file_that_could_not_be_read() {
        use std::os::unix::fs::PermissionsExt;
        let (f, mut t) = (Folder::new(), Places::default());
        let rights = |n| fs::set_permissions(f.0.join("a.log"), fs::Permissions::from_mode(n)).unwrap();
        f.add("a.log", "old 1\nold 2\n");
        rights(0);
        if File::open(f.0.join("a.log")).is_ok() {
            return; // (for root there is no such file)
        }
        let p = f.pattern("a.log");
        t.look(&p, false, 1).unwrap();
        assert_eq!(t.files[0].said(), "Ryvista is not allowed to read this");
        rights(0o644);
        f.add("a.log", "new 1\nnew 2\n");
        let mut t = anew(&t);
        assert_eq!(texts(&mut t, &p, false), ["new 1", "new 2"]);
        assert_eq!(t.files[0].said(), "");
    }

    /// What was read and not written down is read again after a program was killed: as the same documents.
    #[test]
    fn the_same_documents_after_a_new_start() {
        let (f, mut t) = (Folder::new(), Places::default());
        let p = f.pattern("a.log");
        f.add("a.log", "2027-01-01T10:00:00Z start\n{\"message\": \"x\"}\n");
        assert_eq!(texts(&mut t, &p, true).len(), 2);
        let mut again = anew(&t);
        f.add("a.log", "foo\nbar\nbaz\n");
        assert_eq!(texts(&mut t, &p, true), ["foo\nbar\nbaz"]);
        assert_eq!(texts(&mut again, &p, true), ["foo\nbar\nbaz"]);
    }
}
