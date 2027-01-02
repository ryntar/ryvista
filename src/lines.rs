//! The lines of a log as documents. The page does the same with a file that is loaded (web/src/load.ts), and both are
//! checked with web/src/lines.json.
use std::{collections::BTreeMap, net::IpAddr};

use jiff::{
    SignedDuration, Timestamp, ZonedDateTime,
    civil::{Date, DateTime, Time},
    tz::TimeZone,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json, value::RawValue};

/// A document that grows longer than this is cut: a file without an end to it must not become one.
const LONGEST: usize = 100_000;
/// So many documents of a piece are made at once, and the rest of it later: a short line takes hundreds of times its own length.
pub const DOCS: usize = 1000;

/// What is known of a file from the lines before.
#[derive(Serialize, Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct Lines {
    /// Lines begin with a time: one without it belongs to the line before.
    timed: bool,
    /// The time of the last line that had one, and when the file had been written then.
    at: Option<(String, String)>,
    /// There were letters that are no UTF-8.
    pub odd: bool,
}

/// A line without a time has that of the line before it, when it came no later than this after it.
const TOGETHER: i64 = 2_000;

#[derive(Debug, PartialEq)]
pub struct Record {
    /// Where it begins in the piece, and a number for its first line.
    pub start: usize,
    pub sum: u64,
    pub doc: Map<String, Value>,
    /// Its time, in any case.
    pub at: String,
    /// The line of a document that was JSON, for a database that does not take it as it is.
    pub raw: Option<String>,
}

/// The field that says which file a line came from. Nobody but Ryvista writes it: a database takes `ryvista.file` in a line for
/// the same one.
const FROM: &str = "ryvista";

fn of_ours(key: &str) -> bool {
    key.strip_prefix(FROM)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

impl Record {
    /// The document as it is sent, with `from` in it. A number with more digits than a program can count with stays as it was
    /// written.
    pub fn text(&self, from: &Value) -> Vec<u8> {
        const MANY: usize = 16;
        let long = |t: &str| {
            let mut runs = t.as_bytes().chunk_by(|a, b| a.is_ascii_digit() == b.is_ascii_digit());
            runs.any(|run| run.len() >= MANY && run[0].is_ascii_digit())
        };
        let whole = self.raw.as_ref().filter(|t| long(t));
        let whole = whole.map(|t| with_long_numbers_as_text(t));
        if let Some(mut all) = whole.and_then(|t| serde_json::from_str::<BTreeMap<String, Box<RawValue>>>(&t).ok()) {
            let raw = |v: &Value| serde_json::value::to_raw_value(v).expect("plain data");
            all.retain(|key, _| !of_ours(key));
            all.insert("@timestamp".into(), raw(&self.doc["@timestamp"]));
            all.insert(FROM.into(), raw(from));
            return serde_json::to_vec(&all).expect("plain data");
        }
        let mut doc = self.doc.clone();
        doc.retain(|key, _| !of_ours(key));
        doc.insert(FROM.into(), from.clone());
        serde_json::to_vec(&doc).expect("plain data")
    }
}

/// Elasticsearch refuses a whole document for a number longer than its longest type in a field it does not know yet, and as a
/// text every digit stays and can be found. `t` is JSON that was read already.
fn with_long_numbers_as_text(t: &str) -> String {
    let (mut out, mut rest) = (String::with_capacity(t.len() + 16), t);
    while let Some(c) = rest.chars().next() {
        let len = match c {
            '"' => {
                let mut escaped = false;
                let end = rest[1..].find(|c| {
                    let ends = c == '"' && !escaped;
                    escaped = c == '\\' && !escaped;
                    ends
                });
                end.map_or(rest.len(), |e| e + 2)
            }
            '-' | '0'..='9' => {
                let more = |c: char| !matches!(c, '0'..='9' | '-' | '+' | '.' | 'e' | 'E');
                rest.find(more).unwrap_or(rest.len())
            }
            _ => c.len_utf8(),
        };
        let (part, after) = rest.split_at(len);
        let whole = part.trim_start_matches('-').bytes().all(|b| b.is_ascii_digit());
        if c != '"' && whole && part.len() >= 19 && part.parse::<i64>().is_err() {
            out.extend(["\"", part, "\""]);
        } else {
            out.push_str(part);
        }
        rest = after;
    }
    out
}

/// How a piece of a file ends.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum End {
    /// More is to come: what is not finished waits.
    Open,
    /// Nothing has come for a while: the last document is finished, a line without an end is not.
    Quiet,
    /// All of it.
    Last,
}

impl Lines {
    /// The documents of a piece, and how much of it they take. `written`: the time for lines that say none.
    pub fn read(&mut self, piece: &[u8], mut end: End, written: &str) -> (Vec<Record>, usize) {
        let mut out: Vec<Record> = Vec::new();
        // the document that the next line may belong to
        let mut open: Option<(usize, u64, String, Option<String>)> = None;
        let mut i = 0;
        while i < piece.len() {
            if out.len() >= DOCS {
                end = End::Open;
                break;
            }
            let start = i;
            let line = match piece[i..].iter().position(|b| *b == b'\n') {
                Some(n) => &piece[i..i + n],
                None if end == End::Last => &piece[i..],
                None => break,
            };
            i = (i + line.len() + 1).min(piece.len());
            self.odd |= std::str::from_utf8(line).is_err();
            let (sum, line) = (number(line), clean(line));
            if line.trim_start().starts_with('{')
                && let Ok(doc) = serde_json::from_str::<Map<String, Value>>(&line)
            {
                self.close(&mut open, &mut out, written);
                out.push(Record {
                    sum,
                    ..self.object(start, doc, line, written)
                });
                continue;
            }
            if let Some((doc, at)) = access(&line) {
                self.close(&mut open, &mut out, written);
                (self.timed, self.at) = (true, Some((at.clone(), written.into())));
                out.push(Record {
                    start,
                    sum,
                    doc,
                    at,
                    raw: None,
                });
                continue;
            }
            let stamp = stamp_of(&line);
            if let Some((_, _, text, _)) = &mut open
                && (line.is_empty() || line.starts_with(char::is_whitespace) || (stamp.is_none() && self.timed))
                && text.len() + line.len() < LONGEST
            {
                text.push('\n');
                text.push_str(&line);
                continue;
            }
            self.close(&mut open, &mut out, written);
            if line.trim().is_empty() {
                continue;
            }
            self.timed |= stamp.is_some();
            open = Some((start, sum, line, stamp));
        }
        let used = match &open {
            Some((start, ..)) if end == End::Open => *start,
            _ => i,
        };
        if end != End::Open {
            self.close(&mut open, &mut out, written);
        }
        (out, used)
    }

    fn close(&mut self, open: &mut Option<(usize, u64, String, Option<String>)>, out: &mut Vec<Record>, written: &str) {
        let Some((start, sum, text, stamp)) = open.take() else {
            return;
        };
        let text = text.trim_end();
        let mut doc = Map::new();
        if let Some(level) = level_of(text) {
            doc.insert("level".into(), level.into());
        }
        doc.insert("message".into(), text.into());
        let at = self.time(stamp, written);
        doc.insert("@timestamp".into(), at.clone().into());
        out.push(Record {
            start,
            sum,
            doc,
            at,
            raw: None,
        });
    }

    fn time(&mut self, stamp: Option<String>, written: &str) -> String {
        if let Some(at) = stamp {
            self.at = Some((at, written.into()));
        }
        let ms = |t: &str| t.parse::<Timestamp>().map_or(0, |t| t.as_millisecond());
        match &self.at {
            Some((at, then)) if then == written || ms(written) - ms(then) <= TOGETHER => at.clone(),
            _ => written.into(),
        }
    }

    fn object(&mut self, start: usize, mut doc: Map<String, Value>, line: String, written: &str) -> Record {
        const TIMES: [&str; 8] = ["@timestamp", "timestamp", "time", "ts", "datetime", "date", "@t", "t"];
        let found = TIMES.iter().find_map(|name| match doc.get(*name)? {
            Value::String(s) => date_of(s),
            Value::Number(n) => date_of(&n.to_string()),
            _ => None,
        });
        // (documents each have a time of their own or none: the one before says nothing)
        let at = found.clone().unwrap_or_else(|| written.into());
        if found.is_some() || !doc.contains_key("@timestamp") {
            doc.insert("@timestamp".into(), at.clone().into());
        }
        Record {
            start,
            sum: 0,
            doc,
            at,
            raw: Some(line),
        }
    }
}

/// A short number for some bytes (FNV-1a): the same in each version of the program.
pub fn number(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// A line as text, without the colours of a terminal.
fn clean(line: &[u8]) -> String {
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    let text = String::from_utf8_lossy(line);
    if !text.contains(['\x1b', '\0', '\u{feff}']) {
        return text.into_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text.chars().filter(|c| !matches!(c, '\0' | '\u{feff}')).peekable();
    while let Some(c) = rest.next() {
        if c == '\x1b' && rest.peek() == Some(&'[') {
            rest.next();
            while rest.next_if(|c| c.is_ascii_digit() || *c == ';').is_some() {}
            rest.next_if(char::is_ascii_alphabetic);
        } else {
            out.push(c);
        }
    }
    out
}

/// A line of a web server: who asked for what, and what the answer was.
fn access(line: &str) -> Option<(Map<String, Value>, String)> {
    let (ip, rest) = line.split_once(' ')?;
    let (_, rest) = rest.split_once(' ')?;
    let (user, rest) = rest.split_once(" [")?;
    let (at, rest) = rest.split_once("] \"")?;
    if ip.is_empty() || user.contains(' ') {
        return None;
    }
    let at = date_of(at)?;
    let (request, rest) = rest.split_once("\" ")?;
    let status: u64 = rest.get(..3).filter(|s| all_digits(s))?.parse().ok()?;
    let rest = rest[3..].strip_prefix(' ')?;
    let (size, rest) = rest.split_at(rest.find(' ').unwrap_or(rest.len()));
    if size != "-" && !all_digits(size) {
        return None;
    }
    let mut doc = Map::new();
    let mut put = |name: &str, v: Value| doc.insert(name.into(), v);
    put("@timestamp", at.clone().into());
    put("message", line.into());
    // (some servers write the name of the computer)
    let known = ip.parse::<IpAddr>().is_ok();
    put(if known { "client_ip" } else { "client" }, ip.into());
    put("status", status.into());
    let parts: Vec<&str> = request.split(' ').collect();
    if let [method, path] | [method, path, _] = parts[..]
        && !method.is_empty()
        && method.bytes().all(|b| b.is_ascii_uppercase())
    {
        put("method", method.into());
        put("path", path.into());
    }
    if let Ok(n) = size.parse::<u64>() {
        put("bytes", n.into());
    }
    if user != "-" {
        put("user", user.into());
    }
    let quoted: Vec<&str> = rest.split('"').collect();
    if let [_, from, _, agent, ..] = quoted[..] {
        for (name, v) in [("referrer", from), ("user_agent", agent)] {
            if !matches!(v, "" | "-") {
                put(name, v.into());
            }
        }
    }
    Some((doc, at))
}

fn all_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// How bad it is, from the beginning of a line.
fn level_of(line: &str) -> Option<&'static str> {
    let end = line.char_indices().nth(200).map_or(line.len(), |(i, _)| i);
    let (line, mut i) = (&line[..end], 0);
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let bytes = line.as_bytes();
    while i < bytes.len() {
        if !word(bytes[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && word(bytes[i]) {
            i += 1;
        }
        let w = &line[start..i];
        let before = &line[..start];
        let told = before.ends_with('[')
            || before
                .strip_suffix("level=\"")
                .or_else(|| before.strip_suffix("level="))
                .is_some_and(|b| !b.bytes().last().is_some_and(word));
        if w.bytes().all(|b| b.is_ascii_uppercase()) || (told && w.bytes().all(|b| b.is_ascii_lowercase())) {
            let level = match w.to_ascii_lowercase().as_str() {
                "trace" => "trace",
                "debug" => "debug",
                "info" => "info",
                "notice" => "notice",
                "warn" | "warning" => "warn",
                "error" | "err" => "error",
                "critical" | "fatal" | "panic" => "fatal",
                _ => continue,
            };
            return Some(level);
        }
    }
    None
}

/// Reads a text from left to right.
struct Cursor<'a>(&'a str);

impl Cursor<'_> {
    fn eat(&mut self, one_of: &str) -> bool {
        match self.0.chars().next() {
            Some(c) if one_of.contains(c) => {
                self.0 = &self.0[c.len_utf8()..];
                true
            }
            _ => false,
        }
    }

    /// A number of so many digits.
    fn number(&mut self, least: usize, most: usize) -> Option<u32> {
        let n = self.0.bytes().take(most).take_while(u8::is_ascii_digit).count();
        let found = (n >= least).then(|| self.0[..n].parse().ok()).flatten()?;
        self.0 = &self.0[n..];
        Some(found)
    }

    fn digits(&mut self) -> &str {
        let n = self.0.bytes().take_while(u8::is_ascii_digit).count();
        let (found, rest) = self.0.split_at(n);
        self.0 = rest;
        found
    }

    /// 2027-01-02T10:11:12.345+06:00, and what people write in place of it. Without a zone it is a time of this computer.
    /// `short`: the time may be missing, and numbers may have one digit.
    fn iso(&mut self, short: bool) -> Option<String> {
        let least = if short { 1 } else { 2 };
        let y = self.number(4, 4)?;
        self.eat("-/").then_some(())?;
        let mo = self.number(least, 2)?;
        self.eat("-/").then_some(())?;
        let day = day_of(y, mo, self.number(least, 2)?)?;
        if short && self.0.is_empty() {
            return Some(text_of(utc(day.to_datetime(Time::midnight()))?, ""));
        }
        self.eat("T ").then_some(())?;
        let h = self.number(least, 2)?;
        self.eat(":").then_some(())?;
        let mi = self.number(2, 2)?;
        let mut s = 0;
        let mut part = String::new();
        let before = self.0;
        if self.eat(":") {
            match self.number(2, 2) {
                Some(n) => s = n,
                None => self.0 = before,
            }
            let before = self.0;
            if self.eat(".,") {
                part = self.digits().chars().take(9).collect();
                if part.is_empty() {
                    self.0 = before;
                }
            }
        }
        let at = clock(day, h, mi, s)?;
        let at = at.checked_add(SignedDuration::from_millis(thousandths(&part))).ok()?;
        let rest = part.get(3..).unwrap_or_default();
        Some(match self.zone() {
            Some(minutes) => {
                let at = utc(at)?.checked_sub(SignedDuration::from_mins(minutes));
                text_of(at.ok()?, rest)
            }
            None => text_of(here(at)?, rest),
        })
    }

    /// The minutes a zone is before the one of Greenwich.
    fn zone(&mut self) -> Option<i64> {
        let before = self.0;
        let apart = self.eat(" ");
        for name in ["Z", "UTC", "GMT"] {
            if let Some(rest) = self.0.strip_prefix(name)
                && !rest.starts_with(|c: char| c.is_ascii_alphanumeric())
            {
                self.0 = rest;
                return Some(0);
            }
        }
        let minus = self.0.starts_with('-');
        if self.eat("+-")
            && let Some(h) = self.number(2, 2)
        {
            let after = self.0;
            self.eat(":");
            let m = self.number(2, 2).or_else(|| {
                self.0 = after;
                // (a number that stands apart may be anything)
                (!apart && !after.starts_with(|c: char| c.is_ascii_digit())).then_some(0)
            });
            // (no clock is further from UTC)
            if let Some(m) = m.filter(|m| h <= 18 && *m <= 59) {
                let all = i64::from(h * 60 + m);
                return Some(if minus { -all } else { all });
            }
        }
        self.0 = before;
        None
    }

    fn month(&mut self) -> Option<u32> {
        const MONTHS: [&str; 12] = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        let n = MONTHS.iter().position(|m| self.0.starts_with(m))?;
        self.0 = &self.0[3..];
        Some(n as u32 + 1)
    }

    /// "Jan  2 10:11:12". These have no year: it is the last one in which this is not in the future.
    fn syslog(&mut self, now: &ZonedDateTime) -> Option<String> {
        let mo = self.month()?;
        self.eat(" ").then_some(())?;
        let d = if self.eat(" ") {
            self.number(1, 1)?
        } else {
            self.number(2, 2)?
        };
        self.eat(" ").then_some(())?;
        let h = self.number(2, 2)?;
        self.eat(":").then_some(())?;
        let mi = self.number(2, 2)?;
        self.eat(":").then_some(())?;
        let s = self.number(2, 2)?;
        let tomorrow = now.datetime().tomorrow().ok()?;
        // (the 29th of February is not in each of them)
        (0..8).find_map(|ago| {
            let at = clock(day_of((now.year() - ago) as u32, mo, d)?, h, mi, s)?;
            (at <= tomorrow).then(|| here(at).map(|t| text_of(t, "")))?
        })
    }

    /// 1767323472, with a fraction or as milliseconds.
    fn epoch(&mut self) -> Option<String> {
        let whole = self.digits().to_string();
        let ms = match whole.len() {
            10 => {
                let before = self.0;
                let part = if self.eat(".") {
                    self.digits().to_string()
                } else {
                    String::new()
                };
                if part.is_empty() {
                    self.0 = before;
                }
                whole.parse::<i64>().ok()? * 1000 + thousandths(&part)
            }
            13 => whole.parse().ok()?,
            _ => return None,
        };
        Some(text_of(Timestamp::from_millisecond(ms).ok()?, ""))
    }
}

fn day_of(y: u32, mo: u32, d: u32) -> Option<Date> {
    Date::new(y as i16, mo as i8, d as i8).ok()
}

fn clock(day: Date, h: u32, mi: u32, s: u32) -> Option<DateTime> {
    let at = Time::new(h as i8, mi as i8, s.min(59) as i8, 0).ok()?;
    // (a second that was put in)
    let more = SignedDuration::from_secs(i64::from(s.saturating_sub(59)));
    (s < 61).then(|| day.to_datetime(at).checked_add(more).ok())?
}

fn thousandths(part: &str) -> i64 {
    format!("{part:0<3}")[..3].parse().unwrap_or(0)
}

/// A time of this computer in the one of Greenwich.
fn here(at: DateTime) -> Option<Timestamp> {
    in_zone(at, &TimeZone::system())
}

fn in_zone(at: DateTime, zone: &TimeZone) -> Option<Timestamp> {
    // (an hour that is there twice is the first one, and one that was left out when the clocks were changed is the next)
    zone.to_ambiguous_timestamp(at).compatible().ok()
}

fn utc(at: DateTime) -> Option<Timestamp> {
    TimeZone::UTC.to_timestamp(at).ok()
}

fn text_of(at: Timestamp, rest: &str) -> String {
    let t = TimeZone::UTC.to_datetime(at);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}{rest}Z",
        t.year(),
        t.month(),
        t.day(),
        t.hour(),
        t.minute(),
        t.second(),
        t.millisecond()
    )
}

/// A moment as documents have it.
pub fn moment(ms: i64) -> String {
    text_of(Timestamp::from_millisecond(ms).unwrap_or_default(), "")
}

/// The time at the beginning of a line.
fn stamp_of(line: &str) -> Option<String> {
    let named = ["time=", "ts=", "timestamp="].iter().find_map(|n| line.strip_prefix(n));
    let line = named.unwrap_or(line);
    let line = line.strip_prefix(['[', '(', '"']).unwrap_or(line);
    let first = line.bytes().next()?;
    if first.is_ascii_uppercase() {
        return Cursor(line).syslog(&ZonedDateTime::now());
    }
    if !first.is_ascii_digit() {
        return None;
    }
    Cursor(line).iso(false).or_else(|| {
        let mut c = Cursor(line);
        c.epoch().filter(|_| c.0.starts_with(char::is_whitespace))
    })
}

/// A time as the database takes it, or nothing.
pub fn date_of(text: &str) -> Option<String> {
    let t = text.trim();
    let whole = |f: &dyn Fn(&mut Cursor) -> Option<String>| {
        let mut c = Cursor(t);
        f(&mut c).filter(|_| c.0.is_empty())
    };
    whole(&|c| c.iso(true))
        .or_else(|| whole(&|c| c.epoch()))
        .or_else(|| whole(&|c| c.syslog(&ZonedDateTime::now())))
        .or_else(|| {
            // 02/Jan/2027:10:11:12 +0600
            whole(&|c| {
                let d = c.number(2, 2)?;
                c.eat("/").then_some(())?;
                let mo = c.month()?;
                c.eat("/").then_some(())?;
                let day = day_of(c.number(4, 4)?, mo, d)?;
                c.eat(":").then_some(())?;
                let h = c.number(2, 2)?;
                c.eat(":").then_some(())?;
                let mi = c.number(2, 2)?;
                c.eat(":").then_some(())?;
                let at = clock(day, h, mi, c.number(2, 2)?)?;
                let at = utc(at)?.checked_sub(SignedDuration::from_mins(c.zone()?));
                Some(text_of(at.ok()?, ""))
            })
        })
}

/// The fields that say which files, which of them, and of which computer.
pub fn from_where() -> Map<String, Value> {
    let word = crate::load::Kind::Keyword.mapping();
    ["file", "follow", "source"]
        .map(|n| (n.into(), word.clone()))
        .into_iter()
        .collect()
}

/// What the index of a log is made with. The rest the database finds out from the documents.
pub fn mapping() -> Value {
    use crate::load::Kind;
    let mut fields = Map::new();
    for (name, kind) in [
        ("@timestamp", Kind::Date),
        ("message", Kind::Text),
        ("level", Kind::Keyword),
        ("client_ip", Kind::Ip),
    ] {
        fields.insert(name.into(), kind.mapping());
    }
    fields.insert("ryvista".into(), json!({"properties": from_where()}));
    // (a text that looks like a time in the first document would refuse every other one)
    json!({"mappings": {"date_detection": false, "properties": fields}})
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: &str = "2027-01-01T00:00:00.000Z";

    fn docs(text: &str) -> Vec<Record> {
        Lines::default().read(text.as_bytes(), End::Last, NOW).0
    }

    #[test]
    fn no_line_says_which_file_it_is_from() {
        for more in ["", ",\"long\":12345678901234567890"] {
            let text = format!(
                "{{\"msg\":\"x\",\"ryvista.file\":\"/b\",\"ryvista.source\":\"o\",\"ryvista\":{{\"file\":\"/c\"}},\"ryvistas\":1{more}}}"
            );
            let sent = docs(&text)[0].text(&json!({"file": "/a"}));
            let sent: Map<String, Value> = serde_json::from_slice(&sent).unwrap();
            assert_eq!(sent["ryvista"], json!({"file": "/a"}));
            assert!(sent.contains_key("ryvistas") && !sent.keys().any(|k| k.starts_with("ryvista.")));
        }
    }

    #[test]
    fn the_same_as_in_the_page() {
        let cases: Vec<Value> = serde_json::from_str(include_str!("../web/src/lines.json")).unwrap();
        for c in cases {
            let words = |v: &Value| match v {
                Value::Number(n) => n.to_string().into(),
                v => v.clone(),
            };
            let found: Vec<Value> = docs(c["text"].as_str().unwrap())
                .into_iter()
                .map(|r| r.doc.iter().map(|(k, v)| (k.clone(), words(v))).collect())
                .collect();
            let wanted = c["docs"].as_array().unwrap();
            assert_eq!(&found, wanted, "{}", c["text"]);
        }
    }

    #[test]
    fn a_line_without_a_time_does_not_get_an_old_one() {
        let mut l = Lines::default();
        let mut read = |text: &str, written: &str| {
            let at = l.read(text.as_bytes(), End::Last, written).0;
            at.into_iter().map(|r| r.at).collect::<Vec<_>>()
        };
        let old = "2026-12-01T00:00:00.000Z";
        assert_eq!(read("2026-12-01T00:00:00Z INFO started\n", NOW), [old]);
        // what was there with it belongs to it, and what came much later does not
        assert_eq!(read("disk is full\n", NOW), [old]);
        assert_eq!(read("disk is full\n", "2027-01-01T00:00:01.500Z"), [old]);
        let later = "2027-01-01T00:00:04.000Z";
        assert_eq!(read("disk is full\n", later), [later]);
    }

    #[test]
    fn many_short_lines_are_read_in_parts() {
        let text = "1\n".repeat(2 * DOCS + 7);
        let (mut l, mut from, mut all) = (Lines::default(), 0, Vec::new());
        while from < text.len() {
            let (docs, used) = l.read(&text.as_bytes()[from..], End::Last, NOW);
            assert!(docs.len() <= DOCS + 1 && used > 0);
            all.extend(docs.iter().map(|d| from + d.start));
            from += used;
        }
        assert_eq!(all, (0..2 * DOCS + 7).map(|n| 2 * n).collect::<Vec<_>>());
    }

    #[test]
    fn what_is_not_finished_waits() {
        let text = b"2027-01-01T10:00:00Z ERROR a\n\tat b\n2027-01-01T10:00:01Z c\n  d\n2027-01-01T10:0";
        let mut l = Lines::default();
        let (got, used) = l.read(text, End::Open, NOW);
        assert_eq!((got.len(), used), (1, 35));
        let (got, more) = l.read(&text[used..], End::Quiet, NOW);
        assert_eq!((got.len(), got[0].start), (1, 0));
        assert_eq!(got[0].doc["message"], "2027-01-01T10:00:01Z c\n  d");
        // a line that belongs to one already written keeps its time
        let (got, _) = l.read(b"  e\n", End::Quiet, NOW);
        assert_eq!(got[0].at, "2027-01-01T10:00:01.000Z");
        let (got, _) = l.read(&text[used + more..], End::Last, NOW);
        assert_eq!(got.len(), 1);
        assert_eq!(Lines::default().read(b"{\"a\":1}\n{\"a\"", End::Open, NOW).1, 8);
    }

    #[test]
    fn lines_without_a_time_get_one() {
        let got = docs("started\nready\n{\"n\": 1}\n{\"ts\": 1767323472.5}\n{\"@timestamp\": \"soon\"}\n");
        let at: Vec<&str> = got.iter().map(|r| r.at.as_str()).collect();
        assert_eq!(at, [NOW, NOW, NOW, "2026-01-02T03:11:12.500Z", NOW]);
        assert_eq!(got[2].doc["@timestamp"], NOW);
        assert_eq!(got[3].doc["@timestamp"], "2026-01-02T03:11:12.500Z");
        assert_eq!(got[4].doc["@timestamp"], "soon");
    }

    #[test]
    fn no_clock_shows_such_a_time() {
        assert!(date_of("2027-01-01T10:00:00+05:30").is_some());
        for bad in [
            "2027-01-01T10:00:00+99:99",
            "2027-01-01T10:00:00-05:60",
            "2027-01-01T10:00:99Z",
        ] {
            assert_eq!(date_of(bad), None, "{bad}");
        }
    }

    #[test]
    fn times_without_a_year() {
        let now = Date::constant(2027, 1, 1).at(12, 0, 0, 0);
        let now = now.to_zoned_datetime(TimeZone::system()).unwrap();
        let of = |s: &str| Cursor(s).syslog(&now).unwrap();
        assert_eq!(of("Dec 31 10:00:00")[..4], *"2026");
        assert_eq!(of("Jan  1 11:00:00")[..4], *"2027");
        assert_eq!(of("Feb 29 11:00:00")[..4], *"2024");
    }

    #[test]
    fn a_long_number_stays_as_it_is_written() {
        let line = r#"{"id":123456789012345678901234567890,"in":{"big":[-18446744073709551617,9007199254740993,0.12345678901234567]},"t\\\\":"é\\\" 99999999999999999999","ts":"2027-01-01T10:00:00Z"}"#;
        let got = docs(line).remove(0).text(&json!({"file": "a"}));
        let got = String::from_utf8(got).unwrap();
        for part in [
            "\"id\":\"123456789012345678901234567890\"",
            "{\"big\":[\"-18446744073709551617\",9007199254740993,0.12345678901234567]}",
            " 99999999999999999999\"",
            "\"@timestamp\":\"2027-01-01T10:00:00.000Z\"",
            "\"ryvista\":{\"file\":\"a\"}",
        ] {
            assert!(got.contains(part), "{got}");
        }
    }

    #[test]
    fn hours_when_the_clocks_are_changed() {
        let zone = TimeZone::get("America/New_York").unwrap();
        for (here, there) in [
            ("2027-03-14T01:30:00", "2027-03-14T06:30:00Z"),
            ("2027-03-14T02:30:00", "2027-03-14T07:30:00Z"),
            ("2027-11-07T01:30:00", "2027-11-07T05:30:00Z"),
        ] {
            assert_eq!(in_zone(here.parse().unwrap(), &zone), there.parse().ok(), "{here}");
        }
    }

    #[test]
    fn nothing_makes_it_stop() {
        let hard = "é[ 2027-1:-+ZJan{\"}\n\t\u{1b}[\0\"GET";
        let all: Vec<char> = hard.chars().collect();
        let mut n = 7usize;
        for _ in 0..20_000 {
            let text: String = (0..30)
                .map(|_| {
                    n = n.wrapping_mul(1_103_515_245).wrapping_add(12_345) & 0x7fff_ffff;
                    all[(n >> 8) % all.len()]
                })
                .collect();
            let (got, used) = Lines::default().read(text.as_bytes(), End::Last, NOW);
            assert_eq!(used, text.len());
            assert!(got.iter().all(|r| r.at.ends_with('Z')));
        }
    }
}
