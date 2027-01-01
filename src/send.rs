//! Where messages of alerts go: a chat of Telegram, a mailbox, or any address that takes JSON.
use std::{sync::LazyLock, time::Duration};

use lettre::{
    AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor, message::Mailbox,
    transport::smtp::authentication::Credentials,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    alerts::{Notice, named},
    db::why,
};

const TELEGRAM: &str = "https://api.telegram.org";
const WAIT: Duration = Duration::from_secs(20);

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Target {
    pub name: String,
    #[serde(flatten)]
    pub way: Way,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Way {
    Telegram {
        #[serde(default)]
        token: String,
        /// The number of a chat, or @name of a channel.
        chat: String,
        /// One's own server of the same interface. Empty: that of Telegram.
        #[serde(default)]
        server: String,
    },
    Mail {
        server: String,
        port: u16,
        security: Security,
        #[serde(default)]
        user: String,
        #[serde(default)]
        password: String,
        from: String,
        to: String,
    },
    Web {
        #[serde(default)]
        url: String,
    },
}

#[derive(Debug, Serialize, Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Security {
    /// From the first byte on, mostly port 465.
    Tls,
    /// After a greeting, mostly port 587.
    Starttls,
    None,
}

impl Target {
    /// What the page may see: everything but the secrets.
    pub fn shown(&self) -> Value {
        let mut v = serde_json::to_value(self).expect("plain data");
        for secret in ["token", "password"] {
            if v[secret].is_string() {
                v[secret] = "".into();
            }
        }
        // (the address itself lets anyone write there)
        if let Way::Web { url } = &self.way {
            let host = reqwest::Url::parse(url)
                .ok()
                .and_then(|u| u.host_str().map(String::from));
            v["url"] = "".into();
            v["host"] = host.into();
        }
        v
    }

    /// Secrets that were left empty stay as they were, unless they would go to another server.
    pub fn keep(&mut self, old: &Target) {
        let take = |new: &mut String, old: &String| {
            if new.is_empty() {
                new.clone_from(old);
            }
        };
        match (&mut self.way, &old.way) {
            (
                Way::Telegram { token, server, .. },
                Way::Telegram {
                    token: t, server: s, ..
                },
            ) if server == s => take(token, t),
            (
                Way::Mail {
                    password, server, user, ..
                },
                Way::Mail {
                    password: p,
                    server: s,
                    user: u,
                    ..
                },
            ) if server == s && user == u => take(password, p),
            (Way::Web { url }, Way::Web { url: u }) => take(url, u),
            _ => {}
        }
    }

    pub fn check(&self) -> Result<(), String> {
        named(&self.name)?;
        match &self.way {
            Way::Telegram { token, chat, server } => {
                let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, ':' | '-' | '_');
                if !token.contains(':') || !token.chars().all(plain) {
                    return Err("The token of a bot looks like 123456:ABC-def, @BotFather gives it to you".into());
                }
                if chat.trim().is_empty() {
                    return Err("Write the number of the chat, or @name of a channel".into());
                }
                if !server.is_empty() {
                    address(server)?;
                }
            }
            Way::Mail {
                server,
                security,
                password,
                from,
                to,
                ..
            } => {
                let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':');
                if server.is_empty() || !server.chars().all(plain) {
                    return Err("Write the name of the mail server, for example smtp.example.com".into());
                }
                let here = matches!(server.as_str(), "localhost" | "127.0.0.1" | "::1");
                if *security == Security::None && !password.is_empty() && !here {
                    return Err("Without encryption everyone on the way could read the password".into());
                }
                mailbox(from)?;
                mailboxes(to)?;
            }
            Way::Web { url } => address(url)?,
        }
        Ok(())
    }
}

fn address(url: &str) -> Result<(), String> {
    match reqwest::Url::parse(url) {
        Ok(u) if matches!(u.scheme(), "http" | "https") && u.host_str().is_some() => Ok(()),
        _ => Err("Write the address as https://example.com/…".into()),
    }
}

fn mailbox(text: &str) -> Result<Mailbox, String> {
    text.trim()
        .parse()
        .map_err(|_| format!("{text:?} is no address of a mailbox"))
}

fn mailboxes(text: &str) -> Result<Vec<Mailbox>, String> {
    text.split(',').map(mailbox).collect()
}

/// (Redirects are not followed: a message goes where it was told to, or nowhere.)
static HTTP: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(WAIT)
        .build()
        .expect("a client")
});

/// Errors never have a token or an address with one in them.
pub async fn send(target: &Target, n: &Notice) -> Result<(), String> {
    let link = n.link.as_ref().map(|l| format!("\n{l}")).unwrap_or_default();
    let text = format!("{}\n{}{link}", n.title, n.text);
    match &target.way {
        Way::Telegram { token, chat, server } => {
            let server = if server.is_empty() { TELEGRAM } else { server };
            let url = format!("{}/bot{token}/sendMessage", server.trim_end_matches('/'));
            let body = json!({"chat_id": chat.trim(), "text": text, "link_preview_options": {"is_disabled": true}});
            post(&url, &body).await
        }
        // (Slack, Mattermost and others read `text`, Discord reads `content`)
        Way::Web { url } => {
            let body = json!({"text": text, "content": text, "title": n.title, "message": n.text, "link": n.link});
            post(url, &body).await
        }
        Way::Mail {
            server,
            port,
            security,
            user,
            password,
            from,
            to,
        } => {
            let mut mail = Message::builder().from(mailbox(from)?).subject(&n.title);
            for to in mailboxes(to)? {
                mail = mail.to(to);
            }
            let mail = mail.body(format!("{}{link}\n", n.text)).map_err(|e| e.to_string())?;
            type Smtp = AsyncSmtpTransport<Tokio1Executor>;
            let way = match security {
                Security::Tls => Smtp::relay(server).map_err(|e| why(&e))?,
                Security::Starttls => Smtp::starttls_relay(server).map_err(|e| why(&e))?,
                Security::None => Smtp::builder_dangerous(server.as_str()),
            };
            let mut way = way.port(*port).timeout(Some(WAIT));
            if !user.is_empty() {
                way = way.credentials(Credentials::new(user.clone(), password.clone()));
            }
            let sent = tokio::time::timeout(2 * WAIT, way.build().send(mail)).await;
            sent.map_err(|_| "the mail server took too long".to_string())?
                .map(drop)
                .map_err(|e| why(&e))
        }
    }
}

async fn post(url: &str, body: &Value) -> Result<(), String> {
    let answer = HTTP.post(url).json(body).send().await.map_err(|e| {
        if e.is_timeout() {
            "it took too long".to_string()
        } else {
            why(&e.without_url())
        }
    })?;
    let status = answer.status();
    if status.is_success() {
        return Ok(());
    }
    // (Telegram says what is wrong)
    let text = answer.text().await.unwrap_or_default();
    let said = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|v| v["description"].as_str().map(String::from));
    Err(said.map_or(format!("it answered {status}"), |s| s.chars().take(300).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(v: Value) -> Target {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn secrets_stay_here() {
        let bot = target(json!({"name": "a", "kind": "telegram", "token": "1:x", "chat": "5"}));
        let mail = target(
            json!({"name": "m", "kind": "mail", "server": "h", "port": 465, "security": "tls", "user": "u",
            "password": "pw", "from": "a@b.c", "to": "d@e.f, g@h.i"}),
        );
        let web = target(json!({"name": "w", "kind": "web", "url": "https://h.example/secret"}));
        for t in [&bot, &mail, &web] {
            assert_eq!(t.check(), Ok(()));
            let shown = t.shown().to_string();
            assert!(
                !shown.contains("1:x") && !shown.contains("pw") && !shown.contains("secret"),
                "{shown}"
            );
        }
        assert_eq!(web.shown()["host"], "h.example");
        // left empty, they stay, but not for another server
        let mut new = target(mail.shown());
        new.keep(&mail);
        assert!(matches!(&new.way, Way::Mail { password, .. } if password == "pw"));
        let mut elsewhere = mail.shown();
        elsewhere["server"] = "other".into();
        let mut new = target(elsewhere);
        new.keep(&mail);
        assert!(matches!(&new.way, Way::Mail { password, .. } if password.is_empty()));
    }

    #[test]
    fn senseless_targets_are_refused() {
        for bad in [
            json!({"name": "a", "kind": "telegram", "token": "1:x/../y", "chat": "5"}),
            json!({"name": "a", "kind": "telegram", "token": "1:x", "chat": ""}),
            json!({"name": "a", "kind": "web", "url": "file:///etc/passwd"}),
            json!({"name": "a", "kind": "mail", "server": "h.example", "port": 25, "security": "none", "user": "u",
                   "password": "p", "from": "a@b.c", "to": "a@b.c"}),
            json!({"name": "a", "kind": "mail", "server": "h", "port": 25, "security": "tls", "from": "a", "to": "b@c.d"}),
        ] {
            assert!(target(bad.clone()).check().is_err(), "{bad}");
        }
    }
}
