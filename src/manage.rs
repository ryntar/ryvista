//! What can be changed in a database, where that was switched on for it: this list and nothing else. Every change is for one
//! thing with its full name, never for a pattern.
use axum::http::{Method, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    db::{Db, Error},
    load::Kind,
    places::wild,
    query,
};

#[derive(Debug, Deserialize, Clone)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    CreateIndex {
        index: String,
        shards: u32,
        /// Nothing: as many as the database gives an index by itself.
        replicas: Option<u32>,
        /// The fields that are known before, with their types.
        #[serde(default)]
        fields: Vec<(String, Kind)>,
    },
    /// Fields an index does not have yet. Those it has keep their types: the database refuses others.
    AddFields {
        index: String,
        fields: Vec<(String, Kind)>,
    },
    DeleteIndex {
        index: String,
    },
    CloseIndex {
        index: String,
    },
    OpenIndex {
        index: String,
    },
    Replicas {
        index: String,
        replicas: u32,
    },
    AddAlias {
        index: String,
        alias: String,
    },
    RemoveAlias {
        index: String,
        alias: String,
    },
    DeleteStream {
        stream: String,
    },
    /// Documents of a stream go after so many days, or never.
    KeepStream {
        stream: String,
        days: Option<u32>,
    },
    /// A new policy, or one of this form in the place of another.
    PutPolicy {
        policy: String,
        days: u32,
        rollover_days: Option<u32>,
        rollover_gb: Option<u32>,
        replace: bool,
    },
    DeletePolicy {
        policy: String,
    },
    ApplyPolicy {
        index: String,
        policy: String,
    },
    LeavePolicy {
        index: String,
    },
    PutRepository {
        repository: String,
        location: String,
    },
    /// Forgets a place for backups. What is in it stays.
    ForgetRepository {
        repository: String,
    },
    CreateSnapshot {
        repository: String,
        snapshot: String,
        indices: String,
    },
    DeleteSnapshot {
        repository: String,
        snapshot: String,
    },
    /// The indices come back under new names, with `before` in front.
    Restore {
        repository: String,
        snapshot: String,
        indices: String,
        before: String,
    },
    CreateUser {
        user: String,
        password: String,
        roles: Vec<String>,
    },
    Password {
        user: String,
        password: String,
    },
    Roles {
        user: String,
        roles: Vec<String>,
    },
    TurnUser {
        user: String,
        on: bool,
    },
    DeleteUser {
        user: String,
    },
    CreateRole {
        role: String,
        indices: Vec<String>,
        rights: Rights,
    },
    DeleteRole {
        role: String,
    },
}

#[derive(Debug, Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum Rights {
    Read,
    Write,
    All,
}

type Request = (Method, String, Option<Value>);

/// The name of one thing as a part of a path.
fn part(name: &str) -> Result<String, String> {
    let bad = name.is_empty()
        || name.len() > 255
        || name.starts_with(['_', '-', '+', '<'])
        || matches!(name, "." | "..")
        || name.contains(['*', ',', '?'])
        || name.contains(char::is_control);
    if bad {
        return Err(format!("{name:?} cannot be a name"));
    }
    let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.');
    let letters = name.bytes().map(|b| {
        if plain(b) {
            (b as char).to_string()
        } else {
            format!("%{b:02X}")
        }
    });
    Ok(letters.collect())
}

/// An index people made. Those the database keeps for itself begin with a point.
pub fn own_index(name: &str) -> Result<String, String> {
    if name.starts_with('.') && !name.starts_with(".ds-") {
        return Err(format!("{name} belongs to the database itself"));
    }
    part(name)
}

fn up_to(n: u32, most: u32, what: &str) -> Result<u32, String> {
    if n > most {
        return Err(format!("{what}: {most} at most"));
    }
    Ok(n)
}

impl Action {
    fn request(&self) -> Result<Request, String> {
        use Action::*;
        let days = |n: u32| match n {
            1..=36_500 => Ok(format!("{n}d")),
            _ => Err("Write a number of days".to_string()),
        };
        Ok(match self {
            CreateIndex {
                index,
                shards,
                replicas,
                fields,
            } => {
                let shards = up_to((*shards).max(1), 1024, "Shards")?;
                let mut body = json!({"settings": {"number_of_shards": shards}});
                if let Some(n) = *replicas {
                    body["settings"]["number_of_replicas"] = up_to(n, 20, "Replicas")?.into();
                }
                if !fields.is_empty() {
                    body["mappings"] = properties(fields);
                }
                (Method::PUT, format!("/{}", own_index(index)?), Some(body))
            }
            AddFields { index, fields } => (
                Method::PUT,
                format!("/{}/_mapping", own_index(index)?),
                Some(properties(fields)),
            ),
            DeleteIndex { index } => (Method::DELETE, format!("/{}", own_index(index)?), None),
            CloseIndex { index } => (Method::POST, format!("/{}/_close", own_index(index)?), None),
            OpenIndex { index } => (Method::POST, format!("/{}/_open", own_index(index)?), None),
            Replicas { index, replicas } => {
                let body = json!({"index": {"number_of_replicas": up_to(*replicas, 20, "Replicas")?}});
                (Method::PUT, format!("/{}/_settings", own_index(index)?), Some(body))
            }
            AddAlias { index, alias } => (
                Method::PUT,
                format!("/{}/_alias/{}", own_index(index)?, part(alias)?),
                None,
            ),
            RemoveAlias { index, alias } => (
                Method::DELETE,
                format!("/{}/_alias/{}", own_index(index)?, part(alias)?),
                None,
            ),
            DeleteStream { stream } => (Method::DELETE, format!("/_data_stream/{}", own_index(stream)?), None),
            KeepStream { stream, days: n } => {
                let body = match n {
                    Some(n) => json!({"data_retention": days(*n)?}),
                    None => json!({}),
                };
                (
                    Method::PUT,
                    format!("/_data_stream/{}/_lifecycle", own_index(stream)?),
                    Some(body),
                )
            }
            PutPolicy {
                policy,
                days: n,
                rollover_days,
                rollover_gb,
                ..
            } => {
                let mut rollover = json!({});
                if let Some(n) = rollover_days {
                    rollover["max_age"] = days(*n)?.into();
                }
                if let Some(gb) = rollover_gb {
                    rollover["max_primary_shard_size"] = format!("{}gb", (*gb).max(1)).into();
                }
                let hot = match rollover.as_object().is_some_and(|r| r.is_empty()) {
                    true => json!({"actions": {}}),
                    false => json!({"actions": {"rollover": rollover}}),
                };
                let phases = json!({"hot": hot, "delete": {"min_age": days(*n)?, "actions": {"delete": {}}}});
                let body = json!({"policy": {"phases": phases}});
                (Method::PUT, format!("/_ilm/policy/{}", part(policy)?), Some(body))
            }
            DeletePolicy { policy } => (Method::DELETE, format!("/_ilm/policy/{}", part(policy)?), None),
            ApplyPolicy { index, policy } => {
                part(policy)?;
                let body = json!({"index": {"lifecycle": {"name": policy}}});
                (Method::PUT, format!("/{}/_settings", own_index(index)?), Some(body))
            }
            LeavePolicy { index } => (Method::POST, format!("/{}/_ilm/remove", own_index(index)?), None),
            PutRepository { repository, location } => {
                if location.trim().is_empty() {
                    return Err("Write the folder on the server of the database".into());
                }
                let body = json!({"type": "fs", "settings": {"location": location.trim()}});
                (Method::PUT, format!("/_snapshot/{}", part(repository)?), Some(body))
            }
            ForgetRepository { repository } => (Method::DELETE, format!("/_snapshot/{}", part(repository)?), None),
            CreateSnapshot {
                repository,
                snapshot,
                indices,
            } => {
                query::index_path(indices)?;
                let body = json!({"indices": indices, "include_global_state": false});
                let path = format!(
                    "/_snapshot/{}/{}?wait_for_completion=false",
                    part(repository)?,
                    part(snapshot)?
                );
                (Method::PUT, path, Some(body))
            }
            DeleteSnapshot { repository, snapshot } => (
                Method::DELETE,
                format!("/_snapshot/{}/{}", part(repository)?, part(snapshot)?),
                None,
            ),
            Restore {
                repository,
                snapshot,
                indices,
                before,
            } => {
                query::index_path(indices)?;
                // (never over what is there: the names have to be new ones)
                let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_');
                if before.is_empty() || !before.chars().all(plain) || before.starts_with(['-', '_']) {
                    return Err("Write a beginning for the new names, for example restored-".into());
                }
                let body = json!({"indices": indices, "include_global_state": false, "include_aliases": false,
                                  "rename_pattern": "^(.+)$", "rename_replacement": format!("{before}$1"),
                                  // (its policy counts from the day the index was made, and would delete it at once)
                                  "ignore_index_settings": ["index.lifecycle.name", "index.lifecycle.rollover_alias"]});
                let path = format!("/_snapshot/{}/{}/_restore", part(repository)?, part(snapshot)?);
                (Method::POST, path, Some(body))
            }
            CreateUser { user, password, roles } => {
                let body = json!({"password": password, "roles": roles});
                (Method::PUT, format!("/_security/user/{}", part(user)?), Some(body))
            }
            // (the rest of the body is filled in by `run`)
            Roles { user, roles } => (
                Method::PUT,
                format!("/_security/user/{}", part(user)?),
                Some(json!({"roles": roles})),
            ),
            Password { user, password } => {
                let path = format!("/_security/user/{}/_password", part(user)?);
                (Method::POST, path, Some(json!({"password": password})))
            }
            TurnUser { user, on } => {
                let what = if *on { "_enable" } else { "_disable" };
                (Method::PUT, format!("/_security/user/{}/{what}", part(user)?), None)
            }
            DeleteUser { user } => (Method::DELETE, format!("/_security/user/{}", part(user)?), None),
            CreateRole { role, indices, rights } => {
                let indices: Vec<&str> = indices.iter().map(|i| i.trim()).filter(|i| !i.is_empty()).collect();
                if indices.is_empty() {
                    return Err("Write the indices of this role, for example logs-*".into());
                }
                let rights = match rights {
                    Rights::Read => json!(["read", "view_index_metadata"]),
                    Rights::Write => json!([
                        "read",
                        "view_index_metadata",
                        "write",
                        "create_index",
                        "auto_configure",
                        "maintenance"
                    ]),
                    Rights::All => json!(["all"]),
                };
                let body = json!({"cluster": ["monitor"], "indices": [{"names": indices, "privileges": rights}]});
                (Method::PUT, format!("/_security/role/{}", part(role)?), Some(body))
            }
            DeleteRole { role } => (Method::DELETE, format!("/_security/role/{}", part(role)?), None),
        })
    }

    /// Where something of this name would be already. A new one never takes the place of another by mistake.
    fn taken(&self) -> Result<Option<String>, String> {
        Ok(match self {
            Action::PutPolicy {
                policy, replace: false, ..
            } => Some(format!("/_ilm/policy/{}", part(policy)?)),
            Action::PutRepository { repository, .. } => Some(format!("/_snapshot/{}", part(repository)?)),
            Action::CreateUser { user, .. } => Some(format!("/_security/user/{}", part(user)?)),
            Action::CreateRole { role, .. } => Some(format!("/_security/role/{}", part(role)?)),
            _ => None,
        })
    }

    /// `who`: the one who wants it, for the log.
    pub async fn run(&self, db: &Db, auth: Option<&axum::http::HeaderValue>, who: &str) -> Result<Value, Error> {
        let (method, path, mut body) = self.request()?;
        if let Some(at) = self.taken()? {
            match db.read(auth, Method::GET, &at, None).await {
                Ok(v) if v.as_object().is_some_and(|v| !v.is_empty()) => {
                    return Err(Error::new(StatusCode::CONFLICT, "There is one with this name already"));
                }
                Ok(_) => {}
                Err(e) if e.status == StatusCode::NOT_FOUND => {}
                Err(e) => return Err(e),
            }
        }
        if let (Action::Roles { user, .. }, Some(body)) = (self, &mut body) {
            // the database takes a user as a whole: what is not sent again would be lost
            let now = db.read(auth, Method::GET, &path, None).await?;
            for key in ["full_name", "email", "metadata", "enabled"] {
                body[key] = now[user][key].clone();
            }
        }
        if let Action::Restore {
            repository,
            snapshot,
            indices,
            before,
        } = self
        {
            // the database itself refuses to write over an open index, but not over a closed one
            let at = format!(
                "/_snapshot/{}/{}?filter_path=snapshots.indices",
                part(repository)?,
                part(snapshot)?
            );
            let of = db.read(auth, Method::GET, &at, None).await?;
            let at = format!("/_cat/indices/{before}*?format=json&h=index&expand_wildcards=closed,hidden");
            let closed = db.read(auth, Method::GET, &at, None).await?;
            let names = of["snapshots"][0]["indices"].as_array().into_iter().flatten();
            let names = names.filter_map(|n| n.as_str()).filter(|n| chosen(indices, n));
            let taken = names.map(|n| format!("{before}{n}"));
            let there = |name: &String| closed.as_array().is_some_and(|c| c.iter().any(|i| i["index"] == *name));
            if let Some(name) = taken.into_iter().find(there) {
                let text = format!("There is a closed index {name} already: choose another beginning for the names");
                return Err(Error::new(StatusCode::CONFLICT, text));
            }
        }
        let to = path.split('?').next().unwrap_or_default();
        println!("{}: {who}: {method} {to}", db.name);
        db.read(auth, method, &path, body).await
    }
}

fn properties(fields: &[(String, Kind)]) -> Value {
    let known = fields.iter().map(|(name, kind)| (name.clone(), kind.mapping()));
    json!({"properties": Value::Object(known.collect())})
}

/// Whether a list as `logs-*,-logs-old` has this name in it. The last part that fits decides.
fn chosen(list: &str, name: &str) -> bool {
    let parts = list.split(',').map(str::trim).filter(|p| !p.is_empty());
    parts.fold(None, |now, p| match p.strip_prefix('-') {
        Some(not) if wild(not, name) => Some(false),
        // (a list that only leaves out something begins with all)
        Some(_) => now.or(Some(true)),
        None if p == "_all" || wild(p, name) => Some(true),
        None => now.or(Some(false)),
    }) == Some(true)
}

/// What there is, for the page to show before something is changed.
pub fn list(what: &str, of: &str) -> Result<String, Error> {
    let path = match what {
        "aliases" => "/_alias",
        "explain" => "/*/_ilm/explain?filter_path=indices.*.policy,indices.*.phase,indices.*.age,indices.*.failed_step",
        "streams" => {
            "/_data_stream?filter_path=data_streams.name,data_streams.ilm_policy,data_streams.lifecycle,data_streams.indices.index_name"
        }
        "policies" => "/_ilm/policy",
        "repositories" => "/_snapshot",
        "snapshots" => {
            let keep = "snapshots.snapshot,snapshots.state,snapshots.indices,snapshots.data_streams,snapshots.start_time_in_millis,snapshots.duration_in_millis,snapshots.failures.reason";
            return Ok(format!("/_snapshot/{}/_all?filter_path={keep}", part(of)?));
        }
        "users" => "/_security/user",
        "roles" => "/_security/role",
        _ => return Err(Error::new(StatusCode::NOT_FOUND, "There is nothing here")),
    };
    Ok(path.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(v: Value) -> Result<Request, String> {
        serde_json::from_value::<Action>(v)
            .map_err(|e| e.to_string())?
            .request()
    }

    #[test]
    fn one_thing_at_a_time() {
        let (method, path, _) = request(json!({"do": "delete_index", "index": "logs-1"})).unwrap();
        assert_eq!((method, path.as_str()), (Method::DELETE, "/logs-1"));
        for bad in [
            "",
            "*",
            "logs-*",
            "a,b",
            "_all",
            "-a",
            ".",
            "..",
            ".security-7",
            "<logs-{now/d}>",
            "a?b",
        ] {
            for what in ["delete_index", "close_index", "open_index", "leave_policy"] {
                assert!(request(json!({"do": what, "index": bad})).is_err(), "{what} {bad}");
            }
            assert!(request(json!({"do": "delete_user", "user": bad})).is_err() || bad == ".security-7");
        }
        let (_, path, _) = request(json!({"do": "delete_user", "user": "../a/b c"})).unwrap();
        assert_eq!(path, "/_security/user/..%2Fa%2Fb%20c");
        assert!(request(json!({"do": "delete_everything"})).is_err());
        assert!(request(json!({"do": "delete_index", "index": "a", "more": 1})).is_err());
    }

    #[test]
    fn what_a_list_of_indices_means() {
        for (list, name, is) in [
            ("a", "a", true),
            ("a", "b", false),
            ("a, b*", "b1", true),
            ("*,-b*", "b1", false),
            ("*,-b*", "a", true),
            ("-b*", "a", true),
            ("b*,-b1", "b2", true),
            ("_all", "x", true),
        ] {
            assert_eq!(chosen(list, name), is, "{list} {name}");
        }
    }

    #[test]
    fn a_restore_never_overwrites() {
        let restore = |before: &str| {
            request(json!({"do": "restore", "repository": "r", "snapshot": "s", "indices": "logs-*", "before": before}))
        };
        for bad in ["", "-x", "_x", "A", "a/b", "$1"] {
            assert!(restore(bad).is_err(), "{bad}");
        }
        let body = restore("old-").unwrap().2.unwrap();
        assert_eq!(body["rename_replacement"], "old-$1");
        assert_eq!(body["ignore_index_settings"][0], "index.lifecycle.name");
    }

    #[test]
    fn policies() {
        let policy = |more: Value| {
            let mut v = json!({"do": "put_policy", "policy": "p", "days": 30, "replace": false});
            v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            request(v)
        };
        let phases = &policy(json!({"rollover_days": 1})).unwrap().2.unwrap()["policy"]["phases"];
        assert_eq!(phases["delete"], json!({"min_age": "30d", "actions": {"delete": {}}}));
        assert_eq!(phases["hot"]["actions"]["rollover"], json!({"max_age": "1d"}));
        // (by mistake 0 days would mean: delete at once)
        assert!(policy(json!({"days": 0})).is_err());
        assert!(request(json!({"do": "keep_stream", "stream": "s", "days": 0})).is_err());
    }
}
