//! The query language of Kibana, `status >= 500 and not level: debug`, as a query of the database.
//!
//! There is no switch between the two languages. What only this one has (words as `and`, `or`, `not` in small letters, comparing
//! with `>=`, nested documents in `{}`) makes a text KQL. Everything else is read by the database in its own language, where
//! the simple things mean the same.
use serde_json::{Map, Value, json};

use crate::computed::Computed;

#[derive(Debug, Clone, PartialEq)]
enum Token {
    /// Its letters, and which of them are stars that stand for anything.
    Word {
        text: String,
        stars: Vec<usize>,
        quoted: bool,
        bare: bool,
    },
    Colon,
    Than(&'static str),
    Open,
    Close,
    Begin,
    End,
}
use Token::{Begin, Close, Colon, End, Open, Than, Word};

const DEEP: usize = 40;

/// What has to be known to read a question: the computed fields, where someone wrote its times (empty: in UTC), and the field with
/// the time of the documents.
#[derive(Clone, Copy, Default)]
pub struct Around<'a> {
    pub made: &'a [Computed],
    pub zone: &'a str,
    pub time: &'a str,
}

/// A moment as people write it without a zone: a year, a month, a day or a time of it, or counted from now.
fn is_moment(text: &str) -> bool {
    if text.starts_with("now") {
        return true;
    }
    let form = |form: &str| {
        text.len() == form.len()
            && (text.bytes().zip(form.bytes())).all(|(a, b)| if b == b'0' { a.is_ascii_digit() } else { a == b })
    };
    let all = "0000-00-00T00:00:00";
    [4, 7, 10, 13, 16, 19].into_iter().any(|n| form(&all[..n]))
}

impl Around<'_> {
    pub fn computed(&self, field: &str) -> bool {
        self.made.iter().any(|c| c.name == field)
    }

    /// A question in the language of the database.
    pub fn text(&self, mut how: Value) -> Value {
        if !self.zone.is_empty() {
            how["time_zone"] = self.zone.into();
        }
        json!({"query_string": how})
    }

    /// What is as long as it was written, on the clock of the one who wrote it: `2027-01-01` is that whole day. The database takes a
    /// zone only for a range. None: there is no such moment, or no clock.
    pub fn moment(&self, field: &str, text: &str) -> Option<Value> {
        let is = field == self.time && !self.zone.is_empty() && is_moment(text);
        is.then(|| {
            self.range(
                field,
                Map::from_iter(["gte", "lte"].map(|end| (end.into(), text.into()))),
            )
        })
    }

    /// A range of a field. With a zone where its ends may be times: a text that is no number, or a year, and no computed field, as
    /// there are none with times.
    pub fn range(&self, field: &str, mut ends: Map<String, Value>) -> Value {
        let time = |v: &Value| v.as_str().is_some_and(|t| t.parse::<f64>().is_err() || is_moment(t));
        if !self.zone.is_empty() && !self.computed(field) && ends.values().any(time) {
            ends.insert("time_zone".into(), self.zone.into());
        }
        json!({"range": about(field, Value::Object(ends))})
    }
}

/// The text without stars that say nothing new, and how many are left: `a**` is `a*`, and each star is work for the database.
/// What is in quotes stays as it is, where quotes have a meaning. Its stars count all the same: whether a quote is one depends
/// on the language, and in `/"/` it is none.
pub fn starred(text: &str, quotes: bool) -> (String, usize) {
    let (mut out, mut stars) = (String::with_capacity(text.len()), 0);
    let (mut escaped, mut quoted, mut star) = (false, false, false);
    for c in text.chars() {
        let literal = escaped;
        let now = c == '*' && !escaped && !quoted;
        quoted ^= quotes && c == '"' && !escaped;
        escaped = c == '\\' && !escaped;
        if now && star {
            continue;
        }
        stars += usize::from(c == '*' && !literal);
        star = now;
        out.push(c);
    }
    (out, stars)
}

fn tokens(text: &str) -> Option<Vec<Token>> {
    let mut out = Vec::new();
    let mut all = text.chars().peekable();
    while let Some(c) = all.next() {
        let than = |equal: bool| match (c, equal) {
            ('<', true) => "lte",
            ('<', false) => "lt",
            (_, true) => "gte",
            _ => "gt",
        };
        out.push(match c {
            c if c.is_whitespace() => continue,
            ':' => Colon,
            '(' => Open,
            ')' => Close,
            '{' => Begin,
            '}' => End,
            '<' | '>' => Than(than(all.next_if_eq(&'=').is_some())),
            '"' => {
                let mut text = String::new();
                loop {
                    match all.next()? {
                        '"' => break,
                        '\\' => text.push(all.next()?),
                        c => text.push(c),
                    }
                }
                Word {
                    text,
                    stars: vec![],
                    quoted: true,
                    bare: false,
                }
            }
            first => {
                let (mut text, mut stars, mut bare) = (String::new(), vec![], true);
                let mut c = first;
                loop {
                    match c {
                        '\\' => {
                            bare = false;
                            text.push(all.next()?);
                        }
                        '*' => {
                            stars.push(text.len());
                            text.push('*');
                        }
                        c => text.push(c),
                    }
                    match all.next_if(|c| !c.is_whitespace() && !"():<>{}\"".contains(*c)) {
                        Some(next) => c = next,
                        None => break,
                    }
                }
                Word {
                    text,
                    stars,
                    quoted: false,
                    bare,
                }
            }
        });
    }
    Some(out)
}

fn is(t: Option<&Token>, word: &str) -> bool {
    matches!(t, Some(Word { text, bare: true, .. }) if text.eq_ignore_ascii_case(word))
}

/// A word that can be the name of a field, with something after it that asks about a field.
fn asks(t: &[Token], at: usize) -> bool {
    matches!(t.get(at), Some(Word { text, quoted, .. })
        if *quoted || text.starts_with(|c: char| c.is_alphabetic() || "_@*".contains(c)))
        && matches!(t.get(at + 1), Some(Colon | Than(_)))
}

/// What a text in this language asks for, or nothing when it is none. A condition about a computed field (`made`) is always read
/// here: not every database finds these with its own language.
pub fn read(text: &str, of: Around) -> Option<Value> {
    let t = tokens(text)?;
    // (words that mean more to the database than here: with these it reads the text itself)
    let marked = t.iter().any(|t| {
        matches!(t, Word { text, quoted: false, .. }
        if text.contains(['~', '^', '?']) || text.starts_with(['+', '-', '!', '&', '|']))
    });
    let small = |at: usize, word: &str| matches!(&t[at], Word { text, bare: true, .. } if text == word);
    let ours = (0..t.len()).any(|at| {
        let between = at > 0 && at + 1 < t.len() && !matches!(t[at - 1], Colon);
        (between && (small(at, "and") || small(at, "or")))
            || (small(at, "not") && at + 1 < t.len() && (asks(&t, at + 1) || t[at + 1] == Open) && begins(&t, at))
            || (matches!(t[at], Than(_)) && at > 0 && asks(&t, at - 1))
            || (t[at] == Begin && at > 0 && t[at - 1] == Colon)
            // (the database takes no such word there)
            || (t[at] == Colon && at > 0 && asks(&t, at - 1) && matches!(t.get(at + 1), Some(Word { text, quoted: false, .. }) if text.starts_with('-')))
            || (t[at] == Colon && at > 0 && matches!((&t[at - 1], t.get(at + 1)), (Word { text, .. }, Some(Word { text: value, .. }))
                if !marked && of.moment(text, value).is_some()))
            || (t[at] == Colon && at > 0 && matches!(&t[at - 1], Word { text, stars, .. } if of.computed(text) || (!stars.is_empty() && text != "*")))
    });
    // (a range as the database writes it)
    let theirs = t
        .windows(2)
        .any(|w| matches!(w, [Colon, Word { text, bare: true, .. }] if text.starts_with(['[', '/'])))
        || t.windows(4)
            .any(|w| matches!(w, [Colon, Begin, _, Word { text, bare: true, .. }] if text == "TO"));
    if !ours || theirs {
        return None;
    }
    let mut r = Reader {
        t: &t,
        of,
        at: 0,
        path: String::new(),
        deep: 0,
    };
    let q = r.any()?;
    (r.at == t.len()).then_some(q)
}

/// A new condition can begin here.
fn begins(t: &[Token], at: usize) -> bool {
    at == 0 || matches!(t[at - 1], Open | Begin) || is(t.get(at - 1), "and") || is(t.get(at - 1), "or") || {
        // (`level: error not host: a`)
        asks(t, at + 1)
    }
}

struct Reader<'a> {
    t: &'a [Token],
    of: Around<'a>,
    at: usize,
    /// The nested documents this is about, with a point at the end.
    path: String,
    deep: usize,
}

fn all_of(mut all: Vec<Value>) -> Value {
    if all.len() == 1 {
        return all.remove(0);
    }
    json!({"bool": {"filter": all}})
}

fn any_of(mut all: Vec<Value>) -> Value {
    if all.len() == 1 {
        return all.remove(0);
    }
    json!({"bool": {"should": all, "minimum_should_match": 1}})
}

fn none_of(q: Value) -> Value {
    json!({"bool": {"must_not": [q]}})
}

fn about(field: &str, v: Value) -> Value {
    Value::Object(Map::from_iter([(field.to_string(), v)]))
}

/// A computed field has a value as a whole, and no words that could be found.
fn exactly(field: &str, words: &[&Token]) -> Value {
    let (mut whole, mut pattern, mut any) = (vec![], vec![], false);
    for w in words {
        let Word { text, stars, .. } = w else { continue };
        any |= !stars.is_empty();
        whole.push(text.as_str());
        let hide = |(at, c): (usize, char)| match c {
            '*' if stars.contains(&at) => "*".to_string(),
            '*' | '?' | '\\' => format!("\\{c}"),
            c => c.to_string(),
        };
        pattern.push(text.char_indices().map(hide).collect::<String>());
    }
    if any {
        return json!({"wildcard": about(field, json!({"value": pattern.join(" ")}))});
    }
    json!({"term": about(field, json!(whole.join(" ")))})
}

/// Words for the language of the database, where nothing but the stars has a meaning.
fn plain(words: &[&Token]) -> String {
    let word = |w: &&Token| {
        let Word {
            text, stars, quoted, ..
        } = w
        else {
            return String::new();
        };
        if *quoted {
            return format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""));
        }
        if matches!(text.as_str(), "AND" | "OR" | "NOT") {
            return format!("\\{text}");
        }
        let mut out = String::new();
        for (at, c) in text.char_indices() {
            match c {
                '*' if stars.contains(&at) => out.push('*'),
                c if c.is_alphanumeric() => out.push(c),
                // (these two cannot be escaped there)
                '<' | '>' => out.push(' '),
                c => out.extend(['\\', c]),
            }
        }
        out
    };
    words.iter().map(word).collect::<Vec<_>>().join(" ")
}

impl<'a> Reader<'a> {
    fn eat(&mut self, t: &Token) -> Option<()> {
        (self.t.get(self.at) == Some(t)).then(|| self.at += 1)
    }

    fn word(&mut self, word: &str) -> bool {
        let yes = is(self.t.get(self.at), word);
        self.at += usize::from(yes);
        yes
    }

    fn any(&mut self) -> Option<Value> {
        self.deep += 1;
        if self.deep > DEEP {
            return None;
        }
        let mut all = vec![self.all()?];
        while self.word("or") {
            all.push(self.all()?);
        }
        self.deep -= 1;
        Some(any_of(all))
    }

    fn all(&mut self) -> Option<Value> {
        let mut all = vec![self.one()?];
        loop {
            match self.t.get(self.at) {
                None | Some(Close | End) => break,
                t if is(t, "or") => break,
                // (conditions beside each other are all meant)
                _ => {
                    self.word("and");
                    all.push(self.one()?);
                }
            }
        }
        Some(all_of(all))
    }

    fn one(&mut self) -> Option<Value> {
        if self.word("not") {
            self.deep += 1;
            if self.deep > DEEP {
                return None;
            }
            let q = self.one()?;
            self.deep -= 1;
            return Some(none_of(q));
        }
        if self.eat(&Open).is_some() {
            let q = self.any()?;
            self.eat(&Close)?;
            return Some(q);
        }
        if !matches!(self.t.get(self.at + 1), Some(Colon | Than(_))) {
            let words = self.words()?;
            return Some(self.of.text(json!({
                "query": plain(&words), "default_operator": "AND", "lenient": true, "analyze_wildcard": true
            })));
        }
        let Some(Word { text, stars, .. }) = self.t.get(self.at) else {
            return None;
        };
        let field = format!("{}{text}", self.path);
        let many = !stars.is_empty();
        self.at += 1;
        // (`status:>=500` is how the database writes it)
        let colon = self.eat(&Colon).is_some();
        match self.t.get(self.at)? {
            Than(how) => {
                self.at += 1;
                let Some(Word { text, stars, .. }) = self.t.get(self.at) else {
                    return None;
                };
                if many || !stars.is_empty() {
                    return None;
                }
                self.at += 1;
                Some(self.of.range(&field, Map::from_iter([(how.to_string(), json!(text))])))
            }
            Begin if colon && !many => {
                self.at += 1;
                let before = std::mem::replace(&mut self.path, format!("{field}."));
                let q = self.any()?;
                self.path = before;
                self.eat(&End)?;
                Some(json!({"nested": {"path": field, "query": q, "score_mode": "none"}}))
            }
            Open if colon => {
                self.at += 1;
                let q = self.values_any(&field, many)?;
                self.eat(&Close)?;
                Some(q)
            }
            _ if colon => self.value(&field, many),
            _ => None,
        }
    }

    /// `level: (error or warn)`: the same, and only values in it.
    fn values_any(&mut self, field: &str, many: bool) -> Option<Value> {
        self.deep += 1;
        if self.deep > DEEP {
            return None;
        }
        let mut any = vec![self.values_all(field, many)?];
        while self.word("or") {
            any.push(self.values_all(field, many)?);
        }
        self.deep -= 1;
        Some(any_of(any))
    }

    fn values_all(&mut self, field: &str, many: bool) -> Option<Value> {
        let mut all = vec![];
        loop {
            let not = self.word("not");
            let q = if self.eat(&Open).is_some() {
                let q = self.values_any(field, many)?;
                self.eat(&Close)?;
                q
            } else {
                self.value(field, many)?
            };
            all.push(if not { none_of(q) } else { q });
            if !self.word("and") {
                return Some(all_of(all));
            }
        }
    }

    /// Words up to the next thing with a meaning. One in front of a colon is a field already.
    fn words(&mut self) -> Option<Vec<&'a Token>> {
        let from = self.at;
        while let Some(Word { .. }) = self.t.get(self.at) {
            let here = self.t.get(self.at);
            let stop = is(here, "and") || is(here, "or") || (is(here, "not") && begins(self.t, self.at));
            if stop || (self.at > from && matches!(self.t.get(self.at + 1), Some(Colon | Than(_)))) {
                break;
            }
            self.at += 1;
        }
        (self.at > from).then(|| self.t[from..self.at].iter().collect())
    }

    fn value(&mut self, field: &str, many: bool) -> Option<Value> {
        let words = self.words()?;
        if let [Word { text, stars, .. }] = words[..]
            && text == "*"
            && stars.len() == 1
        {
            // (not every field the database has for itself can be asked that)
            return Some(match field {
                "*" => json!({"match_all": {}}),
                _ => json!({"exists": {"field": field}}),
            });
        }
        if let [Word { text, stars, .. }] = words[..]
            && !many
            && stars.is_empty()
            && let Some(q) = self.of.moment(field, text)
        {
            return Some(q);
        }
        if !many && self.of.computed(field) {
            return Some(exactly(field, &words));
        }
        let stars = words
            .iter()
            .any(|w| matches!(w, Word { stars, .. } if !stars.is_empty()));
        if many || stars {
            return Some(self.of.text(json!({
                "fields": [field], "query": plain(&words), "default_operator": "OR", "lenient": true, "analyze_wildcard": true
            })));
        }
        // (words beside each other: any of them, and what is in quotes as it is)
        let (mut any, mut loose) = (vec![], vec![]);
        for w in words {
            match w {
                Word { text, quoted: true, .. } => any.push(json!({"match_phrase": about(field, json!(text))})),
                Word { text, .. } => loose.push(text.as_str()),
                _ => {}
            }
        }
        if !loose.is_empty() {
            let loose = json!({"query": loose.join(" "), "lenient": true});
            any.insert(0, json!({"match": about(field, loose)}));
        }
        Some(any_of(any))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stars_that_say_nothing_new() {
        for (text, out, stars) in [
            ("a** b* ***", "a* b* *", 3),
            (r"a\** \\**", r"a\** \\*", 2),
            (r#""a**" "\"**" **"#, r#""a**" "\"**" *"#, 5),
            ("* *", "* *", 2),
        ] {
            assert_eq!(starred(text, true), (out.to_string(), stars), "{text}");
        }
        assert_eq!(starred("\"**", false).0, "\"*");
    }

    /// The zone goes where the question is built, and not where a field has the name of a question.
    #[test]
    fn zones_of_times() {
        let made: Vec<Computed> =
            serde_json::from_value(json!([{"name": "kind", "formula": "upper(m)", "from": []}])).unwrap();
        let q = |text: &str| {
            read(
                text,
                Around {
                    made: &made,
                    zone: "Asia/Tokyo",
                    time: "t",
                },
            )
            .unwrap()
            .to_string()
        };
        assert!(!q("query_string: id and n: 5").contains("time_zone"));
        assert!(!q("kind > \"a\" and range: x").contains("time_zone"));
        assert!(!q("n > 5 and n > \"6.5\"").contains("time_zone"));
        assert_eq!(q("t > now-1d and m: a* and b").matches("time_zone").count(), 3);
        // (a year is a number too)
        assert!(q("u >= 2027").contains("time_zone"));
        // a day after a colon is the same day as one between two others
        let day = |d: &str| json!({"range": {"t": {"gte": d, "lte": d, "time_zone": "Asia/Tokyo"}}}).to_string();
        for text in ["t: \"2026-12-31\"", "t:2026-12-31", "t : 2026-12-31"] {
            assert_eq!(q(text), day("2026-12-31"), "{text}");
        }
        assert_eq!(q("t: 2027"), day("2027"));
        assert!(q("t:2026-12-31 AND m:x").contains(&day("2026-12-31")));
        assert!(!q("u: \"2026-12-31\" and b").contains("range"));
        assert!(!q("t: \"2026-12-31T00:00Z\" and b").contains("range"));
        let of = Around {
            zone: "Asia/Tokyo",
            time: "t",
            made: &[],
        };
        for text in [
            "t:2026-12-31 AND m:x~",
            "t:2026-12-31 -m:x",
            "t:2026-12-31T00:00Z",
            "t:[2026-12-31 TO *]",
        ] {
            assert_eq!(read(text, of), None, "{text}");
        }
    }

    #[test]
    fn what_is_not_ours_stays() {
        for text in [
            "",
            "timeout",
            "file not found",
            "not found",
            "level:error",
            "level:error AND status:500",
            "NOT level:error",
            "status:[400 TO 499] and level:error",
            "status:{400 TO 499}",
            "path:/a.*/ and x:1",
            "status:>=500",
            "a -> b",
            "<html>",
            "List<String>",
            "and",
            "a and",
            "and b",
            "a and (b",
            "a and \"b",
            "x: {y: 1",
            "a and b)",
            "a and level:",
            "a and \\",
            "level: and",
            "a -b",
            "n:[-7 TO 1]",
            "\"n: -7\"",
        ] {
            assert_eq!(read(text, Around::default()), None, "{text}");
        }
        assert_eq!(
            read(
                &format!("{}a and b{}", "(".repeat(5000), ")".repeat(5000)),
                Around::default()
            ),
            None
        );
        assert_eq!(read(&format!("{}a: b", "not ".repeat(5000)), Around::default()), None);
    }

    fn words(text: &str) -> Value {
        json!({"query_string": {"query": text, "default_operator": "AND", "lenient": true, "analyze_wildcard": true}})
    }
    fn is_(f: &str, v: &str) -> Value {
        json!({"match": {f: {"query": v, "lenient": true}}})
    }

    #[test]
    fn conditions() {
        let q = |text: &str| read(text, Around::default()).unwrap_or_else(|| panic!("{text}"));
        let (error, high) = (is_("level", "error"), json!({"range": {"status": {"gte": "500"}}}));
        for text in [
            "status >= 500 and level: error",
            "status>=500 AND level:error",
            "status:>=500 and level : error",
            "(status >= 500) and (level: error)",
            "status >= 500 level: error",
        ] {
            assert_eq!(q(text), json!({"bool": {"filter": [high, error]}}), "{text}");
        }
        // and binds more than or, not more than both
        assert_eq!(
            q("a: 1 or b: 2 and not c: 3"),
            any_of(vec![is_("a", "1"), all_of(vec![is_("b", "2"), none_of(is_("c", "3"))])])
        );
        assert_eq!(q("not level: error"), none_of(error.clone()));
        assert_eq!(q("not (a or b)"), none_of(any_of(vec![words("a"), words("b")])));
        assert_eq!(
            q("level: (error or \"a b\")"),
            any_of(vec![error.clone(), json!({"match_phrase": {"level": "a b"}})])
        );
        assert_eq!(
            q("x < 5 and level: (not error and not warn)"),
            all_of(vec![
                json!({"range": {"x": {"lt": "5"}}}),
                all_of(vec![none_of(error.clone()), none_of(is_("level", "warn"))])
            ])
        );
        assert_eq!(
            q("file not found and level: error"),
            all_of(vec![words("file not found"), error])
        );
        assert_eq!(
            q("host: * and a: b c"),
            all_of(vec![json!({"exists": {"field": "host"}}), is_("a", "b c")])
        );
        let like = |f: &str, v: &str| json!({"query_string": {"fields": [f], "query": v, "default_operator": "OR", "lenient": true, "analyze_wildcard": true}});
        assert_eq!(
            q("host: web-* and l*: x"),
            all_of(vec![like("host", "web\\-*"), like("l*", "x")])
        );
        assert_eq!(
            q("items: { name: pen and n > 2 } or a"),
            any_of(vec![
                json!({"nested": {"path": "items", "score_mode": "none", "query":
                    all_of(vec![is_("items.name", "pen"), json!({"range": {"items.n": {"gt": "2"}}})])}}),
                words("a")
            ])
        );
        assert_eq!(q("machine.os*: win"), like("machine.os*", "win"));
        assert_eq!(q("n: -7"), is_("n", "-7"));
        assert_eq!(
            q("state:-abc x:-2.5"),
            all_of(vec![is_("state", "-abc"), is_("x", "-2.5")])
        );
        assert_eq!(
            q("*: * and a: b"),
            all_of(vec![json!({"match_all": {}}), is_("a", "b")])
        );
        // what would have a meaning, without it
        assert_eq!(q("a: x\\:y\\* and \\and"), all_of(vec![is_("a", "x:y*"), words("and")]));
        assert_eq!(
            q("\"and\" and \\AND and a\\*(b)"),
            all_of(vec![words("\"and\""), words("\\AND"), words("a\\*"), words("b")])
        );
    }

    #[test]
    fn computed_fields_are_compared_as_a_whole() {
        let made = json!([{"name": "speed", "formula": "a", "from": []}]);
        let made: Vec<Computed> = serde_json::from_value(made).unwrap();
        let q = |text: &str| {
            read(
                text,
                Around {
                    made: &made,
                    ..Default::default()
                },
            )
        };
        assert_eq!(q("speed:slow"), Some(json!({"term": {"speed": "slow"}})));
        assert_eq!(q("speed: \"very slow\""), Some(json!({"term": {"speed": "very slow"}})));
        assert_eq!(
            q("speed: s*w\\?"),
            Some(json!({"wildcard": {"speed": {"value": "s*w\\?"}}}))
        );
        assert_eq!(q("speed: *"), Some(json!({"exists": {"field": "speed"}})));
        assert_eq!(q("level:error"), None);
    }
}
