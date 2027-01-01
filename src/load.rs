//! Documents of a file, written into an index. Only where changes were switched on, and always as new documents: none that is
//! there is ever replaced.
use axum::http::{HeaderValue, Method, StatusCode};
use serde::{
    Deserialize, Deserializer,
    de::{Error as _, SeqAccess, Visitor},
};
use serde_json::{Value, json, value::RawValue};

use crate::{
    db::{Db, Error},
    manage::own_index,
};

/// The longest piece of a file the page sends at once.
pub const PIECE: usize = 8 << 20;
/// The most documents in one: each costs the database something, however short it is.
const DOCS: usize = 10_000;
/// Reasons that are told.
const REASONS: usize = 5;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Piece {
    index: String,
    docs: Lines,
    /// Nothing comes after this one: the documents can be found from now on.
    last: bool,
}

/// Documents as a request to write them. They are not taken apart: that would need a hundred times the memory of some texts.
struct Lines {
    text: Vec<u8>,
    count: usize,
}

impl<'de> Deserialize<'de> for Lines {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Docs;
        impl<'de> Visitor<'de> for Docs {
            type Value = Lines;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a list of documents")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut all: A) -> Result<Lines, A::Error> {
                let (mut text, mut count) = (Vec::new(), 0);
                while let Some(doc) = all.next_element::<&RawValue>()? {
                    let doc = doc.get();
                    if !doc.starts_with('{') {
                        return Err(A::Error::custom("a document is an object"));
                    }
                    text.extend_from_slice(b"{\"create\":{}}\n");
                    // (on one line: nothing in a document can pass for a request of its own. Inside of a text there is
                    // no such letter, it would be no JSON)
                    text.extend(doc.bytes().map(|b| if matches!(b, b'\n' | b'\r') { b' ' } else { b }));
                    text.push(b'\n');
                    count += 1;
                    if count > DOCS {
                        return Err(A::Error::custom(format!(
                            "There can be {DOCS} documents in one request"
                        )));
                    }
                }
                Ok(Lines { text, count })
            }
        }
        d.deserialize_seq(Docs)
    }
}

#[derive(Debug, Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Keyword,
    Text,
    Long,
    Double,
    Boolean,
    Date,
    Ip,
    GeoPoint,
}

impl Kind {
    pub fn mapping(self) -> Value {
        match self {
            // (text is found by its words, and the field beside it counts whole values)
            Kind::Text => json!({"type": "text", "fields": {"keyword": {"type": "keyword", "ignore_above": 256}}}),
            Kind::Keyword => json!({"type": "keyword", "ignore_above": 8000}),
            Kind::Long => json!({"type": "long"}),
            Kind::Double => json!({"type": "double"}),
            Kind::Boolean => json!({"type": "boolean"}),
            Kind::Date => json!({"type": "date"}),
            Kind::Ip => json!({"type": "ip"}),
            Kind::GeoPoint => json!({"type": "geo_point"}),
        }
    }
}

impl Piece {
    /// How many were written, how many were not, and why.
    /// `who`: the one who sends them, for the log.
    pub async fn run(self, db: &Db, auth: Option<&HeaderValue>, who: &str) -> Result<Value, Error> {
        let index = own_index(&self.index)?;
        let (mut failed, mut reasons) = (0, Vec::<String>::new());
        let count = self.docs.count;
        if count > 0 {
            let path = format!("/{index}/_bulk?filter_path=errors,items.*.error");
            let answer = db.write(auth, &path, self.docs.text).await?;
            if !answer["errors"].is_boolean() {
                let text = "The database did not say what it wrote";
                return Err(Error::new(StatusCode::BAD_GATEWAY, text));
            }
            for item in answer["items"].as_array().into_iter().flatten() {
                let error = &item["create"]["error"];
                if error.is_null() {
                    continue;
                }
                failed += 1;
                let text = why_not(error);
                if reasons.len() < REASONS && !reasons.contains(&text) {
                    reasons.push(text);
                }
            }
        }
        if count > failed {
            println!("{}: {who}: {} documents into {index}", db.name, count - failed);
        }
        let mut out = json!({"written": count - failed, "failed": failed, "reasons": reasons});
        if self.last {
            // (the documents are written by now, whatever comes of this. Who may write may often not do this, and the
            // database does it on its own after a second)
            let refresh = db.read(auth, Method::POST, &format!("/{index}/_refresh"), None).await;
            if let Err(e) = refresh
                && e.status != StatusCode::FORBIDDEN
            {
                out["note"] = format!("It may take a moment until all of them can be found: {}", e.message).into();
            }
        }
        Ok(out)
    }
}

/// Why the database did not take a document.
pub fn why_not(error: &Value) -> String {
    let mut text = error["reason"].as_str().unwrap_or("no reason given").to_string();
    if let Some(cause) = error["caused_by"]["reason"].as_str() {
        text = format!("{text}: {cause}");
    }
    told(&text)
}

/// The same without the value it is about, for those who may not read the document.
pub fn why_not_only(error: &Value) -> String {
    let text = error["reason"].as_str().unwrap_or("no reason given");
    told(text.split(" Preview of field's value").next().unwrap_or_default())
}

fn told(text: &str) -> String {
    // (each has the place in its own document in front)
    let text = text
        .split_once("] failed to parse")
        .map_or(text.to_string(), |(_, t)| format!("failed to parse{t}"));
    text.chars().take(300).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_document_stays_one_line() {
        let docs = "[{\"m\": \"x\\n{\\\"delete\\\":{}}\",\r\n\"n\":\n{\"delete\":{\"_id\":\"1\"}}\n,\"o\":9007199254740993}, \n{}\n]";
        let read = |docs: &str| {
            serde_json::from_str::<Piece>(&format!("{{\"index\": \"a\", \"last\": true, \"docs\": {docs}}}"))
        };
        let lines = String::from_utf8(read(docs).unwrap().docs.text).unwrap();
        let lines: Vec<Value> = lines
            .split(['\n', '\r'])
            .filter(|l| !l.is_empty())
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines.len(), 4);
        assert!(lines[0] == lines[2] && lines[0]["create"].is_object(), "{lines:?}");
        assert_eq!(lines[1]["o"], 9007199254740993_u64);
        assert!(read("[{\"a\": \"b\nc\"}]").is_err());
        assert!(read("[{\"a\": 1}{}]").is_err());
        assert!(read("[\"x\"]").is_err());
        assert!(read(&format!("[{}{{}}]", "{},".repeat(DOCS - 1))).is_ok());
        assert!(read(&format!("[{}{{}}]", "{},".repeat(DOCS))).is_err());
    }
}
