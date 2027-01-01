//! Documents of a file, written into an index. Only where changes were switched on, and always as new documents: none that is
//! there is ever replaced.
use axum::http::{HeaderValue, Method, StatusCode};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::{
    db::{Db, Error},
    manage::own_index,
};

/// The longest piece of a file the page sends at once.
pub const PIECE: usize = 8 << 20;
/// Reasons that are told.
const REASONS: usize = 5;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Piece {
    index: String,
    docs: Vec<Map<String, Value>>,
    /// Nothing comes after this one: the documents can be found from now on.
    last: bool,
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
    fn lines(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for doc in &self.docs {
            out.extend_from_slice(b"{\"create\":{}}\n");
            // (written anew, on one line: nothing in a document can pass for a request of its own)
            serde_json::to_writer(&mut out, doc).expect("plain data");
            out.push(b'\n');
        }
        out
    }

    /// How many were written, how many were not, and why.
    pub async fn run(&self, db: &Db, auth: Option<&HeaderValue>) -> Result<Value, Error> {
        let index = own_index(&self.index)?;
        let (mut failed, mut reasons) = (0, Vec::<String>::new());
        if !self.docs.is_empty() {
            let path = format!("/{index}/_bulk?filter_path=errors,items.*.error");
            let answer = db.write(auth, &path, self.lines()).await?;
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
        if self.last {
            db.read(auth, Method::POST, &format!("/{index}/_refresh"), None).await?;
        }
        Ok(json!({"written": self.docs.len() - failed, "failed": failed, "reasons": reasons}))
    }
}

/// Why the database did not take a document.
pub fn why_not(error: &Value) -> String {
    let mut text = error["reason"].as_str().unwrap_or("no reason given").to_string();
    if let Some(cause) = error["caused_by"]["reason"].as_str() {
        text = format!("{text}: {cause}");
    }
    // (each has the place in its own document in front)
    let text = text
        .split_once("] failed to parse")
        .map_or(text.clone(), |(_, t)| format!("failed to parse{t}"));
    text.chars().take(300).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_document_stays_one_line() {
        let text = r#"{"index": "a", "last": true, "docs": [{"m": "x\n{\"delete\":{\"_id\":\"1\"}}", "n": 9007199254740993}, {}]}"#;
        let p: Piece = serde_json::from_str(text).unwrap();
        let lines = String::from_utf8(p.lines()).unwrap();
        assert_eq!(lines.lines().count(), 4);
        assert!(lines.contains("9007199254740993"));
        assert!(serde_json::from_str::<Piece>(r#"{"index": "a", "last": true, "docs": ["x"]}"#).is_err());
    }
}
