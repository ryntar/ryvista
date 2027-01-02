//! Fields that are in no document and are worked out from the others: `took_ms / 1000`, `between(message, "user ", " ")`.
//!
//! The database can do that with a script (`runtime_mappings`). The script is always written here, out of a small language of
//! its own: nobody can send one.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::formula::Read;

/// The most of them at once.
const MOST: usize = 20;

/// A field of the documents, and how it can be read there.
#[derive(Debug, Serialize, Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum From {
    Number,
    /// A whole number that may be larger than any other type here keeps.
    Unsigned,
    Word,
    Date,
    /// Its words are kept and not the whole: it is read from the document itself.
    Text,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Computed {
    pub name: String,
    pub formula: String,
    /// The fields in the formula.
    from: Vec<(String, From)>,
    #[serde(default)]
    zone: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Number,
    Word,
    Date,
    Yes,
}

impl Kind {
    fn called(self) -> &'static str {
        match self {
            Kind::Number => "a number",
            Kind::Word => "a text",
            Kind::Date => "a time",
            Kind::Yes => "a yes or no",
        }
    }
}

struct Used<'a> {
    name: &'a str,
    from: From,
    /// What stands for it in a document without it.
    or: Option<String>,
    /// What stands for it may be missing too.
    open: bool,
    /// A document without it has no value.
    needed: bool,
}

/// Whether a field has no value, or what stands for it has none.
fn empty(at: usize, from: From) -> String {
    match from {
        From::Number | From::Unsigned => format!("Double.isNaN(f{at})"),
        _ => format!("f{at} == null"),
    }
}

struct Writer<'a> {
    of: &'a Computed,
    /// What is used of the fields, in the order they come.
    fields: Vec<Used<'a>>,
    /// The fields that are used in the second part of a `default`, one list for each we are in. Without them nothing stands
    /// for the first one.
    spare: Vec<Vec<usize>>,
    helpers: BTreeMap<&'static str, &'static str>,
}

type Code = Result<(String, Kind), String>;

/// A text of the script. Nothing in it can end it.
fn text(t: &str) -> Result<String, String> {
    if t.contains(char::is_control) {
        return Err("A text in a formula is on one line".into());
    }
    Ok(format!("'{}'", t.replace('\\', "\\\\").replace('\'', "\\'")))
}

const HELPERS: &[(&str, &str)] = &[
    (
        "round",
        // (what is no number stays none, and a number that has no digits behind the point any longer stays as it is)
        "double round(double x, double by) { if (Double.isNaN(x) || Math.abs(x * by) >= 9.0E15) return x; return Math.round(x * by) / by; }",
    ),
    (
        "lower",
        "String lower(String s) { return s == null ? null : s.toLowerCase(); }",
    ),
    (
        "upper",
        "String upper(String s) { return s == null ? null : s.toUpperCase(); }",
    ),
    ("trim", "String trim(String s) { return s == null ? null : s.trim(); }"),
    (
        "length",
        "double length(String s) { return s == null ? Double.NaN : (double) s.length(); }",
    ),
    (
        "number",
        "double number(String s) { if (s == null) return Double.NaN; try { return Double.parseDouble(s.trim()); } catch (Exception e) { return Double.NaN; } }",
    ),
    (
        "before",
        "String before(String s, String a) { if (s == null || a == null) return null; int i = s.indexOf(a); return i < 0 ? null : s.substring(0, i); }",
    ),
    (
        "after",
        "String after(String s, String a) { if (s == null || a == null) return null; int i = s.indexOf(a); return i < 0 ? null : s.substring(i + a.length()); }",
    ),
    (
        "contains",
        "boolean contains(String s, String a) { return s != null && a != null && s.indexOf(a) >= 0; }",
    ),
    (
        "join",
        // (a field may be joined with itself, and the next one with that: each step would make it so many times longer)
        "String cut(String s) { return s.length() > 10000 ? s.substring(0, 10000) : s; } \
         String join(String a, String b) { return a == null || b == null ? null : cut(cut(a) + cut(b)); }",
    ),
    (
        "same",
        "boolean same(String a, String b) { return a != null && a.equals(b); }",
    ),
    (
        "left",
        "String left(String s, double n) { return s == null || Double.isNaN(n) || n < 0 ? null : (double) s.length() <= n ? s : s.substring(0, (int) n); }",
    ),
    (
        "words",
        // (`v`: the value as the document has it. A whole number may have more digits than a double keeps)
        "String words(double n, def v) { if (v != null && !(v instanceof Double) && !(v instanceof Float)) return String.valueOf(v); return Double.isNaN(n) ? null : n == Math.floor(n) && Math.abs(n) < 1.0E15 ? String.valueOf((long) n) : String.valueOf(n); }",
    ),
];

pub const FUNCTIONS: &str = "round, floor, ceil, abs, min, max, sqrt, length, number, lower, upper, trim, left, before, after, between, join, text, if, contains, default, year, month, day, weekday, hour, minute, seconds";

impl<'a> Writer<'a> {
    fn helper(&mut self, name: &'static str) {
        let (_, code) = HELPERS.iter().find(|(n, _)| *n == name).expect("it is there");
        self.helpers.insert(name, code);
    }

    fn field(&mut self, name: &str, or: Option<String>, open: bool) -> Code {
        let Some((name, from)) = self.of.from.iter().find(|(n, _)| n == name) else {
            return Err(format!("There is no field {name}. A text stands in \"quotes\""));
        };
        let kind = match from {
            From::Number | From::Unsigned => Kind::Number,
            From::Word | From::Text => Kind::Word,
            From::Date => Kind::Date,
        };
        let at = self.fields.iter().position(|f| f.name == name && f.or == or);
        let at = at.unwrap_or_else(|| {
            self.fields.push(Used {
                name,
                from: *from,
                or,
                open,
                needed: false,
            });
            self.fields.len() - 1
        });
        match self.spare.last_mut() {
            Some(used) => used.push(at),
            None => self.fields[at].needed = true,
        }
        Ok((format!("f{at}"), kind))
    }

    fn compare(&mut self, r: &mut Read<'a>) -> Code {
        let (a, kind) = self.sum(r)?;
        let Some(op) = [">=", "<=", "!=", "==", "=", ">", "<"].into_iter().find(|op| r.eat(op)) else {
            return Ok((a, kind));
        };
        let (b, other) = self.sum(r)?;
        if kind != other {
            return Err(format!(
                "{} cannot be compared with {}",
                first(kind.called()),
                other.called()
            ));
        }
        let equal = matches!(op, "=" | "==");
        let code = match kind {
            Kind::Number => format!("({a} {} {b})", if op == "=" { "==" } else { op }),
            Kind::Word if equal || op == "!=" => {
                self.helper("same");
                format!("({}same({a}, {b}))", if equal { "" } else { "!" })
            }
            _ => return Err(format!("{op} compares numbers")),
        };
        Ok((code, Kind::Yes))
    }

    fn numbers(&self, op: &str, (a, ka): (String, Kind), (b, kb): (String, Kind)) -> Code {
        if ka == Kind::Number && kb == Kind::Number {
            return Ok((format!("({a} {op} {b})"), Kind::Number));
        }
        let hint = match op {
            "-" if ka == Kind::Date && kb == Kind::Date => "the time between two is seconds(first, second)",
            "+" if ka == Kind::Word || kb == Kind::Word => "texts are put together with join(a, b)",
            _ => "number(x) makes a number of a text",
        };
        Err(format!("{op} works with numbers; {hint}"))
    }

    fn sum(&mut self, r: &mut Read<'a>) -> Code {
        let mut a = self.product(r)?;
        loop {
            let op = if r.eat("+") {
                "+"
            } else if r.eat("-") {
                "-"
            } else {
                return Ok(a);
            };
            let b = self.product(r)?;
            a = self.numbers(op, a, b)?;
        }
    }

    fn product(&mut self, r: &mut Read<'a>) -> Code {
        let mut a = self.one(r)?;
        loop {
            let op = if r.eat("*") {
                "*"
            } else if r.eat("/") {
                "/"
            } else {
                return Ok(a);
            };
            let b = self.one(r)?;
            a = self.numbers(op, a, b)?;
        }
    }

    fn one(&mut self, r: &mut Read<'a>) -> Code {
        r.deeper()?;
        let got = self.single(r);
        r.back();
        got
    }

    fn single(&mut self, r: &mut Read<'a>) -> Code {
        if r.eat("-") {
            let (a, kind) = self.one(r)?;
            if kind != Kind::Number {
                return Err("- works with numbers".into());
            }
            return Ok((format!("(-{a})"), Kind::Number));
        }
        if r.eat("(") {
            let a = self.compare(r)?;
            r.need(")")?;
            return Ok(a);
        }
        if r.eat("\"") {
            let mut out = String::new();
            let mut letters = r.rest.char_indices();
            while let Some((at, c)) = letters.next() {
                match c {
                    '"' => {
                        r.rest = &r.rest[at + 1..];
                        return Ok((text(&out)?, Kind::Word));
                    }
                    '\\' => out.extend(letters.next().map(|(_, c)| c)),
                    c => out.push(c),
                }
            }
            return Err("A \" is not closed".into());
        }
        if let Some(n) = r.number() {
            // (written so that it is no whole number there: those are divided without the rest)
            return Ok((format!("{n:?}"), Kind::Number));
        }
        let quoted = r.rest.trim_start().starts_with('`');
        let Some(name) = r.name() else {
            return Err(r.stuck("a field, a number or a function"));
        };
        if quoted || !r.eat("(") {
            return self.field(name, None, true);
        }
        if name == "default" {
            let Some(field) = r.name() else {
                return Err("default needs a field: default(user, \"nobody\")".into());
            };
            r.need(",")?;
            self.spare.push(Vec::new());
            let (mut or, kind) = self.compare(r)?;
            let mut used = self.spare.pop().unwrap_or_default();
            used.retain(|i| self.fields[*i].open);
            used.sort_unstable();
            used.dedup();
            r.need(")")?;
            if !used.is_empty() {
                let without: Vec<_> = used.iter().map(|i| empty(*i, self.fields[*i].from)).collect();
                let none = if kind == Kind::Number { "Double.NaN" } else { "null" };
                or = format!("({} ? {none} : {or})", without.join(" || "));
            }
            let (code, is) = self.field(field, Some(or), !used.is_empty())?;
            if is != kind || is == Kind::Date {
                return Err(format!(
                    "{field} is {}, and what stands for it has to be one too",
                    is.called()
                ));
            }
            return Ok((code, is));
        }
        let mut args = Vec::new();
        if !r.eat(")") {
            loop {
                args.push(self.compare(r)?);
                if r.eat(")") {
                    break;
                }
                if !r.eat(",") {
                    return Err(r.stuck(", or )"));
                }
            }
        }
        self.call(name, &args)
    }

    fn call(&mut self, name: &str, args: &[(String, Kind)]) -> Code {
        use Kind::*;
        let kinds: Vec<Kind> = args.iter().map(|a| a.1).collect();
        let a = |i: usize| args[i].0.as_str();
        let number = |code: String| Ok((code, Number));
        let word = |code: String| Ok((code, Word));
        let zone = text(if self.of.zone.is_empty() { "UTC" } else { &self.of.zone })?;
        let date = |what: &str| format!("((double) {}.withZoneSameInstant(ZoneId.of({zone})).{what})", args[0].0);
        match (name, &kinds[..]) {
            ("round", [Number]) => {
                self.helper("round");
                number(format!("round({}, 1.0)", a(0)))
            }
            ("round", [Number, Number]) => {
                let Some(places) = a(1).parse().ok().filter(|n| (0.0..=9.0).contains(n)) else {
                    return Err("round(x, 2): the second is the number of digits, 0 to 9".into());
                };
                let by = format!("{:?}", 10f64.powi(places as i32));
                self.helper("round");
                number(format!("round({}, {by})", a(0)))
            }
            ("floor" | "ceil" | "abs" | "sqrt", [Number]) => number(format!("Math.{name}({})", a(0))),
            ("min" | "max", [Number, Number]) => number(format!("Math.{name}({}, {})", a(0), a(1))),
            ("length" | "number", [Word]) => {
                self.helper(if name == "length" { "length" } else { "number" });
                number(format!("{name}({})", a(0)))
            }
            ("lower" | "upper" | "trim", [Word]) => {
                self.helper(if name == "lower" {
                    "lower"
                } else if name == "upper" {
                    "upper"
                } else {
                    "trim"
                });
                word(format!("{name}({})", a(0)))
            }
            ("before" | "after", [Word, Word]) => {
                self.helper(if name == "before" { "before" } else { "after" });
                word(format!("{name}({}, {})", a(0), a(1)))
            }
            ("between", [Word, Word, Word]) => {
                self.helper("before");
                self.helper("after");
                word(format!("before(after({}, {}), {})", a(0), a(1), a(2)))
            }
            ("left", [Word, Number]) => {
                self.helper("left");
                word(format!("left({}, {})", a(0), a(1)))
            }
            ("contains", [Word, Word]) => {
                self.helper("contains");
                Ok((format!("contains({}, {})", a(0), a(1)), Yes))
            }
            ("text", [Number]) => {
                self.helper("words");
                word(in_words(a(0)))
            }
            ("text", [Word]) => word(a(0).into()),
            ("join", [_, _, ..]) => {
                self.helper("join");
                let mut all = Vec::new();
                for (code, kind) in args {
                    all.push(match kind {
                        Word => code.clone(),
                        Number => {
                            self.helper("words");
                            in_words(code)
                        }
                        _ => {
                            return Err(format!(
                                "join puts texts and numbers together, and not {}",
                                kind.called()
                            ));
                        }
                    });
                }
                word(
                    all.into_iter()
                        .reduce(|a, b| format!("join({a}, {b})"))
                        .expect("two at least"),
                )
            }
            ("if", [Yes, yes, no]) if yes == no && *yes != Date => {
                Ok((format!("({} ? {} : {})", a(0), a(1), a(2)), *yes))
            }
            ("if", _) => {
                Err("if needs a condition and two of the same kind: if(status >= 500, \"bad\", \"good\")".into())
            }
            ("year", [Date]) => number(date("getYear()")),
            ("month", [Date]) => number(date("getMonthValue()")),
            ("day", [Date]) => number(date("getDayOfMonth()")),
            ("weekday", [Date]) => number(date("getDayOfWeek().getValue()")),
            ("hour", [Date]) => number(date("getHour()")),
            ("minute", [Date]) => number(date("getMinute()")),
            ("seconds", [Date, Date]) => number(format!(
                "((double) ({}.toInstant().toEpochMilli() - {}.toInstant().toEpochMilli()) / 1000.0)",
                a(1),
                a(0)
            )),
            _ if FUNCTIONS.split(", ").any(|f| f == name) => {
                let got: Vec<_> = kinds.iter().map(|k| k.called()).collect();
                let got = if got.is_empty() {
                    "nothing".into()
                } else {
                    got.join(", ")
                };
                Err(format!("{name} does not work with {got}"))
            }
            _ => Err(format!("There is no function {name}. There are {FUNCTIONS}")),
        }
    }
}

/// A number as a text. That of a field is taken as the document has it.
fn in_words(code: &str) -> String {
    let field = code.strip_prefix('f').filter(|n| n.bytes().all(|b| b.is_ascii_digit()));
    format!("words({code}, {})", field.map_or("null".into(), |n| format!("v{n}")))
}

fn first(t: &str) -> String {
    let mut letters = t.chars();
    letters
        .next()
        .map(|c| c.to_uppercase().collect::<String>() + letters.as_str())
        .unwrap_or_default()
}

impl Computed {
    /// Its type in the database, and the script.
    pub fn script(&self) -> Result<(&'static str, String), String> {
        let good = |c: char| c.is_alphanumeric() || c == '_';
        if crate::query::longer(&self.name, 100) {
            return Err("The name of a field can have 100 letters".into());
        }
        if self.name.is_empty()
            || !self.name.chars().all(good)
            || self.name.starts_with(|c: char| c == '_' || c.is_numeric())
        {
            return Err("The name of a field has letters, digits and _ only, with a letter at the beginning".into());
        }
        if !self
            .zone
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_/+-:".contains(c))
        {
            return Err("This is no time zone".into());
        }
        if self.formula.trim().is_empty() {
            return Err("Write a formula, for example took_ms / 1000".into());
        }
        let mut w = Writer {
            of: self,
            fields: Vec::new(),
            spare: Vec::new(),
            helpers: BTreeMap::new(),
        };
        let mut r = Read::new(&self.formula)?;
        let (code, kind) = w.compare(&mut r)?;
        r.end()?;
        if w.fields.is_empty() {
            return Err("The formula needs a field of the documents".into());
        }
        let mut out: String = w.helpers.values().map(|h| format!("{h} ")).collect();
        for (i, f) in w.fields.iter().enumerate() {
            out += &read(i, f)?;
        }
        let (kind, end) = match kind {
            Kind::Number => (
                "double",
                format!("double r = {code}; if (Double.isNaN(r) || Double.isInfinite(r)) return; emit(r);"),
            ),
            Kind::Word => ("keyword", format!("String r = {code}; if (r == null) return; emit(r);")),
            Kind::Yes => ("boolean", format!("emit({code});")),
            Kind::Date => return Err("This is a field as it is. Make something of it, as hour(x)".into()),
        };
        Ok((kind, out + &end))
    }
}

/// Puts a field of the document into `f0`, `f1` … A document without it gets no value, or the one that stands for it.
fn read(i: usize, f: &Used) -> Result<String, String> {
    let (name, from, or) = (f.name, f.from, f.or.as_deref());
    let at = text(name)?;
    let kind = match from {
        From::Number | From::Unsigned => "double",
        From::Word | From::Text => "String",
        From::Date => "def",
    };
    let take = match from {
        From::Number => format!("v{i} = doc[{at}].value; f{i} = ((Number) v{i}).doubleValue();"),
        // (Elasticsearch has no `value` of these here, and gives those from 2^63 on as negative ones)
        From::Unsigned => {
            format!("v{i} = Long.toUnsignedString(doc[{at}].get(0)); f{i} = Double.parseDouble(v{i});")
        }
        From::Word => format!("f{i} = String.valueOf(doc[{at}].value);"),
        From::Date => format!("f{i} = doc[{at}].value;"),
        From::Text => format!("f{i} = s{i}.toString();"),
    };
    let (before, there) = if matches!(from, From::Number | From::Unsigned) {
        let there = format!("doc.containsKey({at}) && doc[{at}].size() > 0");
        (format!("def v{i} = null; "), there)
    } else if from == From::Text {
        // (a name with points is a way through objects, or is written so in the document)
        let mut find = format!("def o{i} = params['_source']; def s{i} = o{i} == null ? null : o{i}[{at}]; ");
        if name.contains('.') {
            find += &format!("if (s{i} == null) {{ s{i} = o{i}; ");
            for part in name.split('.') {
                find += &format!(
                    "if (s{i} instanceof Map) s{i} = s{i}[{}]; else s{i} = null; ",
                    text(part)?
                );
            }
            find += "} ";
        }
        (find, format!("s{i} != null"))
    } else {
        (String::new(), format!("doc.containsKey({at}) && doc[{at}].size() > 0"))
    };
    let start = match (or, from) {
        (Some(or), _) => or.to_string(),
        (None, From::Number | From::Unsigned) => "Double.NaN".into(),
        _ => "null".into(),
    };
    let without = match or {
        _ if !f.needed || !f.open => String::new(),
        None => " else return;".into(),
        Some(_) => format!(" if ({}) return;", empty(i, from)),
    };
    Ok(format!(
        "{before}{kind} f{i} = {start}; if ({there}) {{ {take} }}{without} "
    ))
}

/// All of them as the database takes them.
pub fn runtime(all: &[Computed]) -> Result<Value, String> {
    if all.len() > MOST {
        return Err(format!("There can be {MOST} computed fields at most"));
    }
    let mut out = Map::new();
    for c in all {
        let (kind, source) = c.script().map_err(|e| format!("{}: {e}", c.name))?;
        out.insert(c.name.clone(), json!({"type": kind, "script": {"source": source}}));
    }
    Ok(out.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(formula: &str) -> Result<(&'static str, String), String> {
        let from = [
            ("ms", From::Number),
            ("host", From::Word),
            ("t", From::Date),
            ("u", From::Date),
            ("a.b", From::Text),
            ("my-n", From::Number),
            ("ul", From::Unsigned),
        ];
        let from = from.map(|(n, f)| (n.to_string(), f)).to_vec();
        Computed {
            name: "x".into(),
            formula: formula.into(),
            from,
            zone: "Asia/Bishkek".into(),
        }
        .script()
    }

    #[test]
    fn scripts() {
        let (kind, s) = of("ms / 1000 + `my-n` * -2").unwrap();
        assert_eq!(kind, "double");
        assert!(s.contains("double r = ((f0 / 1000.0) + (f1 * (-2.0)));"), "{s}");
        assert!(
            s.starts_with(
                "def v0 = null; double f0 = Double.NaN; if (doc.containsKey('ms') && doc['ms'].size() > 0) {"
            ),
            "{s}"
        );
        assert_eq!(of("if(ms >= 500, \"bad\", lower(host))").unwrap().0, "keyword");
        assert_eq!(of("host = \"a\"").unwrap().0, "boolean");
        assert!(
            of("hour(t) + seconds(t, u)")
                .unwrap()
                .1
                .contains("ZoneId.of('Asia/Bishkek')")
        );
        let (_, s) = of("between(a.b, \"user \", \" \")").unwrap();
        assert!(
            s.contains("params['_source']") && s.contains("s0['b']") && !s.contains("doc["),
            "{s}"
        );
        assert!(of("default(ms, 0) + 1").unwrap().1.contains("double f0 = 0.0;"));
        assert!(!of("default(ms, 0) + 1").unwrap().1.contains("else return"));
        // what stands for a field may be missing too, and only there
        let (_, s) = of("default(host, a.b)").unwrap();
        assert!(
            s.contains("(f0 == null ? null : f0)") && s.contains(" if (f1 == null) return;"),
            "{s}"
        );
        assert!(!s.contains("else return"), "{s}");
        let (_, s) = of("join(default(host, a.b), a.b)").unwrap();
        assert_eq!(s.matches("else return").count(), 1, "{s}");
    }

    #[test]
    fn a_text_stays_a_text() {
        let (_, s) = of(r#"join(host, "'); System.exit(1); //\\\"")"#).unwrap();
        assert!(s.contains(r#"'\'); System.exit(1); //\\"'"#), "{s}");
        assert!(of("join(host, \"a\nb\")").is_err());
        let whole = of("ul / 1").unwrap().1;
        assert!(
            whole.contains("Long.toUnsignedString") && !whole.contains(".value"),
            "{whole}"
        );
    }

    #[test]
    fn what_is_wrong_is_said() {
        for (formula, part) in [
            ("", "Write a formula"),
            ("ms +", "ends where"),
            ("nope / 2", "no field nope"),
            ("host + 1", "join(a, b)"),
            ("t - u", "seconds(first, second)"),
            ("foo(ms)", "no function foo"),
            ("lower(ms)", "lower does not work with a number"),
            ("if(ms, 1, 2)", "if needs a condition"),
            ("host > \"a\"", "compares numbers"),
            ("t", "Make something of it"),
            ("1 + 2", "needs a field"),
            ("host = ms", "cannot be compared"),
            ("\"a", "not closed"),
            ("round(ms, ms)", "number of digits"),
            ("ms ms", "an operation"),
        ] {
            let e = of(formula).unwrap_err();
            assert!(e.contains(part), "{formula}: {e}");
        }
        for deep in ["(", "-", "lower("] {
            assert!(of(&deep.repeat(150)).is_err());
        }
        for (name, zone) in [("a b", ""), ("_id", ""), ("a'", ""), ("1a", ""), ("a", "x'y")] {
            let c = Computed {
                name: name.into(),
                formula: "ms".into(),
                from: vec![("ms".into(), From::Number)],
                zone: zone.into(),
            };
            assert!(c.script().is_err(), "{name}");
        }
    }

    /// A letter is a letter, however many bytes it has.
    #[test]
    fn long_names_and_formulas() {
        let of = |name: &str, formula: &str| {
            let c = json!({"name": name, "formula": formula, "from": [["ж", "word"]]});
            serde_json::from_value::<Computed>(c).unwrap().script()
        };
        let long = format!("join(ж, \"{}\")", "ж".repeat(900));
        assert!(of(&"б".repeat(100), &long).is_ok());
        assert!(of(&"б".repeat(101), "upper(ж)").unwrap_err().contains("100 letters"));
        assert!(of("x", &long.repeat(2)).unwrap_err().contains("1000 letters"));
    }
}
