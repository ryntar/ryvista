//! Numbers made of numbers: `count(level: error) / count() * 100`. The database counts and measures the parts, and the rest is
//! reckoned here: not every database can do it in every place of an answer.
use serde_json::{Value, json};

use crate::{
    kql::Around,
    query::{Metric, asked},
};

/// The most parts of one formula.
const PARTS: usize = 12;
const DEEP: usize = 40;
pub const LONG: usize = 1_000;

/// Reads a text from left to right. Shared with the computed fields.
pub struct Read<'a> {
    pub rest: &'a str,
    deep: usize,
}

impl<'a> Read<'a> {
    pub fn new(text: &'a str) -> Result<Self, String> {
        if crate::query::longer(text, LONG) {
            return Err(format!("A formula has at most {LONG} letters"));
        }
        Ok(Self { rest: text, deep: 0 })
    }

    pub fn deeper(&mut self) -> Result<(), String> {
        self.deep += 1;
        if self.deep > DEEP {
            return Err("This formula has too many brackets in each other".into());
        }
        Ok(())
    }

    pub fn back(&mut self) {
        self.deep -= 1;
    }

    pub fn space(&mut self) {
        self.rest = self.rest.trim_start();
    }

    pub fn eat(&mut self, what: &str) -> bool {
        self.space();
        let Some(rest) = self.rest.strip_prefix(what) else {
            return false;
        };
        self.rest = rest;
        true
    }

    pub fn need(&mut self, what: &str) -> Result<(), String> {
        if self.eat(what) { Ok(()) } else { Err(self.stuck(what)) }
    }

    /// What is wrong here.
    pub fn stuck(&self, wanted: &str) -> String {
        let here: String = self.rest.trim_start().chars().take(20).collect();
        if here.is_empty() {
            format!("The formula ends where {wanted} should be")
        } else {
            format!("There should be {wanted} before \"{here}\"")
        }
    }

    pub fn end(&mut self) -> Result<(), String> {
        self.space();
        if self.rest.is_empty() {
            Ok(())
        } else {
            Err(self.stuck("an operation as + or /"))
        }
    }

    pub fn number(&mut self) -> Option<f64> {
        self.space();
        let digits = self
            .rest
            .find(|c: char| !c.is_ascii_digit() && c != '.')
            .unwrap_or(self.rest.len());
        // (1e6 and 2.5e-3 too)
        let signed = self.rest[digits..].strip_prefix(['e', 'E']);
        let power = signed.map_or(0, |e| {
            let sign = usize::from(e.starts_with(['+', '-']));
            let n = e[sign..].bytes().take_while(u8::is_ascii_digit).count();
            if n == 0 { 0 } else { 1 + sign + n }
        });
        let (number, rest) = self.rest.split_at(digits + power);
        let n = number.parse::<f64>().ok().filter(|n| n.is_finite())?;
        self.rest = rest;
        Some(n)
    }

    /// The name of a function or a field; in backticks it may have any letters.
    pub fn name(&mut self) -> Option<&'a str> {
        self.space();
        if let Some(rest) = self.rest.strip_prefix('`') {
            let (name, rest) = rest.split_once('`')?;
            self.rest = rest;
            return (!name.is_empty()).then_some(name);
        }
        let end = self
            .rest
            .find(|c: char| !c.is_alphanumeric() && !"_.@".contains(c))
            .unwrap_or(self.rest.len());
        let (name, rest) = self.rest.split_at(end);
        if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
            return None;
        }
        self.rest = rest;
        Some(name)
    }

    /// Everything up to the bracket that closes this one, which is eaten too.
    fn inside(&mut self) -> Result<&'a str, String> {
        // (a ' begins a text only behind a =, as in kql='…'. Else it belongs to a word: it's)
        let (mut deep, mut quote, mut before) = (0, None, ' ');
        let mut letters = self.rest.char_indices();
        while let Some((at, c)) = letters.next() {
            match (c, quote) {
                ('\\', _) => drop(letters.next()),
                (c, Some(q)) if c == q => quote = None,
                (_, Some(_)) => {}
                ('"', None) => quote = Some(c),
                ('\'', None) if before == '=' => quote = Some(c),
                ('(', None) => deep += 1,
                (')', None) if deep == 0 => {
                    let found = &self.rest[..at];
                    self.rest = &self.rest[at + 1..];
                    return Ok(found.trim());
                }
                (')', None) => deep -= 1,
                _ => {}
            }
            if !c.is_whitespace() {
                before = c;
            }
        }
        Err("A bracket is not closed".into())
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Term {
    Number(f64),
    Part(usize),
    Less(Box<Term>),
    Two(char, Box<Term>, Box<Term>),
}

#[derive(Debug, Clone)]
struct Part {
    /// Nothing: documents are counted.
    of: Option<Metric>,
    query: String,
}

#[derive(Debug, Clone)]
pub struct Formula {
    term: Term,
    parts: Vec<Part>,
}

impl Formula {
    pub fn read(text: &str) -> Result<Self, String> {
        if text.trim().is_empty() {
            return Err("Write a formula, for example count(level: error) / count() * 100".into());
        }
        let mut r = Read::new(text)?;
        let mut parts = Vec::new();
        let term = sum(&mut r, &mut parts)?;
        r.end()?;
        if parts.is_empty() {
            return Err("A formula needs something that is counted or measured, as count()".into());
        }
        Ok(Self { term, parts })
    }

    /// The fields that are measured in it.
    pub fn fields(&self) -> Result<Vec<String>, String> {
        let all = self.parts.iter().filter_map(|p| p.of.as_ref()).map(Metric::fields);
        Ok(all.collect::<Result<Vec<_>, _>>()?.concat())
    }

    /// What the database is asked, each with its name.
    pub fn aggs(&self, name: &str, of: Around) -> Result<Vec<(String, Value)>, String> {
        let mut out = Vec::new();
        for (i, p) in self.parts.iter().enumerate() {
            let inner = match &p.of {
                Some(m) => m.agg("v")?.map(|(agg, _)| agg),
                None => None,
            };
            let agg = match (inner, p.query.is_empty()) {
                (None, true) => continue,
                (Some(agg), true) => agg,
                (None, false) => json!({"filter": asked(&p.query, of)}),
                (Some(agg), false) => json!({"filter": asked(&p.query, of), "aggs": {"v": agg}}),
            };
            out.push((format!("{name}~{i}"), agg));
        }
        Ok(out)
    }

    /// The number of one part of an answer, which has `docs` documents. Nothing where there is nothing to divide by, or to measure.
    pub fn value(&self, name: &str, at: &Value, docs: f64) -> Option<f64> {
        let part = |i: usize| {
            let p = &self.parts[i];
            let got = &at[format!("{name}~{i}")];
            match (&p.of, p.query.is_empty()) {
                (None, true) => Some(docs),
                (None, false) => got["doc_count"].as_f64(),
                (Some(_), true) => measured(got),
                (Some(_), false) => measured(&got["v"]),
            }
        };
        reckon(&self.term, &part).filter(|v| v.is_finite())
    }
}

/// The number in an answer about a metric.
pub fn measured(m: &Value) -> Option<f64> {
    m["value"].as_f64().or(m["values"][0]["value"].as_f64())
}

fn reckon(t: &Term, part: &impl Fn(usize) -> Option<f64>) -> Option<f64> {
    Some(match t {
        Term::Number(n) => *n,
        Term::Part(i) => part(*i)?,
        Term::Less(a) => -reckon(a, part)?,
        Term::Two(op, a, b) => {
            let (a, b) = (reckon(a, part)?, reckon(b, part)?);
            match op {
                '+' => a + b,
                '-' => a - b,
                '*' => a * b,
                _ => a / b,
            }
        }
    })
}

fn sum(r: &mut Read, parts: &mut Vec<Part>) -> Result<Term, String> {
    let mut a = product(r, parts)?;
    loop {
        let op = if r.eat("+") {
            '+'
        } else if r.eat("-") {
            '-'
        } else {
            return Ok(a);
        };
        a = Term::Two(op, a.into(), product(r, parts)?.into());
    }
}

fn product(r: &mut Read, parts: &mut Vec<Part>) -> Result<Term, String> {
    let mut a = one(r, parts)?;
    loop {
        let op = if r.eat("*") {
            '*'
        } else if r.eat("/") {
            '/'
        } else {
            return Ok(a);
        };
        a = Term::Two(op, a.into(), one(r, parts)?.into());
    }
}

fn one(r: &mut Read, parts: &mut Vec<Part>) -> Result<Term, String> {
    if r.eat("-") {
        r.deeper()?;
        let t = one(r, parts)?;
        r.back();
        return Ok(Term::Less(t.into()));
    }
    if r.eat("(") {
        r.deeper()?;
        let t = sum(r, parts)?;
        r.back();
        r.need(")")?;
        return Ok(t);
    }
    if let Some(n) = r.number() {
        return Ok(Term::Number(n));
    }
    let Some(name) = r.name() else {
        return Err(r.stuck("a number or a function as count()"));
    };
    if !r.eat("(") {
        return Err(format!("What of {name}? Write for example avg({name}) or sum({name})"));
    }
    if parts.len() == PARTS {
        return Err(format!("A formula counts or measures at most {PARTS} things"));
    }
    let inside = r.inside()?;
    parts.push(part(name, inside)?);
    Ok(Term::Part(parts.len() - 1))
}

fn part(name: &str, inside: &str) -> Result<Part, String> {
    if name == "count" {
        return Ok(Part {
            of: None,
            query: query(inside),
        });
    }
    let mut r = Read::new(inside)?;
    let known = [
        "avg",
        "average",
        "sum",
        "min",
        "max",
        "unique",
        "unique_count",
        "median",
        "percentile",
    ];
    if !known.contains(&name) {
        return Err(format!(
            "There is no function {name}. There are count, {}",
            known.join(", ")
        ));
    }
    let Some(field) = r.name().map(String::from) else {
        return Err(format!("{name} needs a field: {name}(took_ms)"));
    };
    let mut percent = 50.0;
    if name == "percentile" {
        r.need(",")
            .map_err(|_| "percentile needs a number: percentile(took_ms, 95)".to_string())?;
        // (Kibana writes percentile=95)
        if r.rest.trim_start().starts_with("percentile") {
            r.name();
            r.need("=")?;
        }
        percent = r.number().ok_or("percentile needs a number: percentile(took_ms, 95)")?;
    }
    let of = match name {
        "avg" | "average" => Metric::Avg { field },
        "sum" => Metric::Sum { field },
        "min" => Metric::Min { field },
        "max" => Metric::Max { field },
        "unique" | "unique_count" => Metric::Unique { field },
        _ => Metric::Percentile { field, percent },
    };
    r.space();
    let query = if r.rest.is_empty() {
        String::new()
    } else {
        r.need(",")?;
        query(r.rest)
    };
    of.agg("v")?;
    Ok(Part { of: Some(of), query })
}

/// Only these documents. Kibana writes it as `kql='level: error'`.
fn query(text: &str) -> String {
    let text = text.trim();
    for kind in ["kql", "lucene"] {
        let quoted = text.strip_prefix(kind).and_then(|t| t.trim_start().strip_prefix('='));
        for (quote, escaped) in [("'", "\\'"), ("\"", "\\\"")] {
            if let Some(q) = quoted.and_then(|t| t.trim().strip_prefix(quote)?.strip_suffix(quote)) {
                return q.replace(escaped, quote);
            }
        }
    }
    text.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(text: &str, at: Value, docs: f64) -> Option<f64> {
        Formula::read(text).unwrap().value("m", &at, docs)
    }

    #[test]
    fn reckoning() {
        assert_eq!(value("count() * 2 + 3 - 1", json!({}), 10.0), Some(22.0));
        assert_eq!(value("-(2 - 3) * 4 / 8 * count()", json!({}), 10.0), Some(5.0));
        assert_eq!(value("10 - 2 - 3 + count()", json!({}), 0.0), Some(5.0));
        let error = json!({"m~0": {"doc_count": 5}});
        assert_eq!(
            value("count(level: error) / count() * 100", error.clone(), 50.0),
            Some(10.0)
        );
        assert_eq!(
            value("count(level: error) / count()", json!({"m~0": {"doc_count": 0}}), 0.0),
            None
        );
        let at =
            json!({"m~0": {"value": 6.0}, "m~1": {"doc_count": 9, "v": {"values": [{"key": 95.0, "value": 2.0}]}}});
        assert_eq!(value("sum(bytes)/percentile(ms, 95, host: a)", at, 0.0), Some(3.0));
        assert_eq!(value("avg(x) + 1", json!({"m~0": {"value": null}}), 0.0), None);
    }

    #[test]
    fn numbers_and_quotes_of_others() {
        assert_eq!(value("count() / 1e2 + 2.5E-1", json!({}), 100.0), Some(1.25));
        assert!(Formula::read("1e999").is_err() && Formula::read("2e + 1").is_err());
        let q = |text: &str| Formula::read(text).unwrap().aggs("m", Around::default()).unwrap();
        assert_eq!(q(r#"count(kql="a: \"b c\"")"#), q(r#"count(kql='a: "b c"')"#));
        assert_eq!(q(r#"count(kql="a: 1")"#), q("count(a: 1)"));
    }

    #[test]
    fn questions() {
        let q = |text: &str| Formula::read(text).unwrap().aggs("m1", Around::default()).unwrap();
        assert_eq!(q("count() / 60"), vec![]);
        let words = |q: &str| json!({"query_string": {"query": q, "default_operator": "AND", "lenient": true, "analyze_wildcard": true}});
        let text = r#"count(message: "a) b" (c)) / unique(`my-user`, kql='a: "it\'s"') - average(x)"#;
        assert_eq!(
            q(text),
            vec![
                ("m1~0".into(), json!({"filter": words(r#"message: "a) b" (c)"#)})),
                (
                    "m1~1".into(),
                    json!({"filter": words(r#"a: "it's""#), "aggs": {"v": {"cardinality": {"field": "my-user"}}}})
                ),
                ("m1~2".into(), json!({"avg": {"field": "x"}})),
            ]
        );
        assert_eq!(
            q("percentile(ms, percentile=99)")[0].1["percentiles"]["percents"],
            json!([99.0])
        );
        assert!(q("count(status >= 500 and a: b)")[0].1["filter"]["bool"].is_object());
    }

    #[test]
    fn a_word_may_have_an_apostrophe() {
        for text in [
            "count(k: it's) / count()",
            "count(k: it's and m: \"(\")",
            "count(kql='a: (b) ) c')",
        ] {
            assert!(Formula::read(text).is_ok(), "{text}");
        }
    }

    #[test]
    fn what_is_wrong_is_said() {
        for (text, part) in [
            ("", "Write a formula"),
            ("1 + 2", "needs something"),
            ("count(", "not closed"),
            ("count() count()", "an operation"),
            ("count() /", "ends where"),
            ("took_ms * 2", "What of took_ms"),
            ("mean(x)", "no function mean"),
            ("avg()", "needs a field"),
            ("percentile(x)", "needs a number"),
            ("percentile(x, 200)", "between 0 and 100"),
            ("(count()", "ends where )"),
        ] {
            let e = Formula::read(text).unwrap_err();
            assert!(e.contains(part), "{text}: {e}");
        }
        assert!(Formula::read(&"(".repeat(900)).is_err());
        assert!(Formula::read(&"-".repeat(900)).is_err());
        assert!(Formula::read(&vec!["count()"; 13].join("+")).is_err());
    }
}
