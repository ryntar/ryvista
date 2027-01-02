//! Where messages of alerts go: a chat of Telegram, a mailbox, or any address that takes JSON.
use std::{sync::LazyLock, time::Duration};

use lettre::{
    AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor,
    address::Envelope,
    message::{Mailbox, header::ContentType},
    transport::smtp::authentication::Credentials,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    alerts::{Notice, named},
    db::{upto, why},
    lines::moment,
};

const TELEGRAM: &str = "https://api.telegram.org";
const WAIT: Duration = Duration::from_secs(20);
/// So long someone may think about a message that was sent already.
const ANSWER: Duration = Duration::from_secs(60);
/// The longest answer that is read, when a message was not taken.
const SAID: usize = 64 << 10;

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

    /// Each mailbox gets a letter of its own: one that is gone keeps none from the others. Elsewhere there is one place, without
    /// a name.
    pub fn boxes(&self) -> Vec<String> {
        match &self.way {
            Way::Mail { to, .. } => to.split(',').map(|to| to.trim().to_string()).collect(),
            _ => vec![String::new()],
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
                user,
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
                if !user.is_empty() && password.is_empty() {
                    return Err(format!("Write the password of {user} at {server}"));
                }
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
        .connect_timeout(WAIT)
        .timeout(ANSWER)
        .build()
        .expect("a client")
});

/// The longest messages Telegram and Discord take, with some room, as they count: a picture in the text is two letters.
const LETTERS: usize = 4_000;
const DISCORD: usize = 1_900;

/// A message that did not arrive.
#[derive(Debug)]
pub struct Failed {
    pub text: String,
    /// It was sent, and nobody said anything about it: it may be there all the same.
    pub unsure: bool,
}

impl From<String> for Failed {
    fn from(text: String) -> Self {
        Self { text, unsure: false }
    }
}

/// Title, text and link within so many letters. The text gives way: of several lines, each of which is something that happened,
/// the first ones, as the last one says how it is now.
fn fitted(title: &str, text: &str, link: &str, most: usize) -> String {
    let long = |t: &str| t.encode_utf16().count();
    let cut = |t: &str, most: usize| {
        if long(t) <= most {
            return t.to_string();
        }
        let (mut out, mut n) = (String::new(), 1);
        for c in t.chars() {
            n += c.len_utf16();
            if n > most {
                break;
            }
            out.push(c);
        }
        out + "…"
    };
    let link = if long(link) > most / 2 { "" } else { link };
    let most = most - long(link);
    let whole = format!("{title}\n{text}");
    let lines: Vec<&str> = text.split('\n').collect();
    let without = |n: usize| match n {
        0 => whole.clone(),
        _ => format!("{title}\n(there were {n} more before)\n{}", lines[n..].join("\n")),
    };
    let fits = (0..lines.len()).map(without).find(|t| long(t) <= most);
    fits.unwrap_or_else(|| cut(&without(lines.len() - 1), most)) + link
}

/// Words out of documents call nobody, and lead nowhere under another name: `@everyone`, `[text](address)`.
fn harmless(text: &str) -> String {
    let (mut out, mut before) = (String::with_capacity(text.len()), ' ');
    for c in text.chars() {
        if before == ']' && c == '(' {
            out.push('\u{200b}');
        }
        out.push(c);
        // (the address of a mailbox is none of these)
        if c == '@' && !before.is_alphanumeric() {
            out.push('\u{200b}');
        }
        before = c;
    }
    out
}

/// What goes to a web address. Slack and Mattermost read `text`, Discord reads `content`.
fn web(n: &Notice, link: &str, id: &str) -> Value {
    let (title, text) = (harmless(&n.title), harmless(&n.text));
    let escaped = |t: &str| t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    json!({
        "text": fitted(&escaped(&title), &escaped(&text), &escaped(link), LETTERS),
        "content": fitted(&title, &text, link, DISCORD),
        "allowed_mentions": {"parse": []},
        "title": n.title, "message": n.text, "link": n.link, "at": moment(n.at), "id": id,
    })
}

/// `to`: one of its boxes. `id`: the same when the same is sent again. Errors never have a token or an address with one in them.
pub async fn send(target: &Target, to: &str, n: &Notice, id: &str) -> Result<(), Failed> {
    let link = n.link.as_ref().map(|l| format!("\n{l}")).unwrap_or_default();
    match &target.way {
        Way::Telegram { token, chat, server } => {
            let server = if server.is_empty() { TELEGRAM } else { server };
            let url = format!("{}/bot{token}/sendMessage", server.trim_end_matches('/'));
            let text = fitted(&n.title, &n.text, &link, LETTERS);
            let body = json!({"chat_id": chat.trim(), "text": text, "link_preview_options": {"is_disabled": true}});
            post(&url, &body).await
        }
        Way::Web { url } => post(url, &web(n, &link, id)).await,
        Way::Mail {
            server,
            port,
            security,
            user,
            password,
            from,
            to: all,
        } => {
            let (from, to) = (mailbox(from)?, mailbox(to)?);
            let way = Envelope::new(Some(from.email.clone()), vec![to.email]).map_err(|e| e.to_string())?;
            let mail = Message::builder().header(ContentType::TEXT_PLAIN).message_id(None);
            let mut mail = mail.from(from).subject(&n.title).envelope(way);
            // (everyone sees who else was told)
            for to in mailboxes(all)? {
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
            let sent = sent.map_err(|_| "the mail server took too long".to_string())?;
            sent.map(drop).map_err(|e| why(&e).into())
        }
    }
}

async fn post(url: &str, body: &Value) -> Result<(), Failed> {
    let answer = HTTP.post(url).json(body).send().await.map_err(|e| Failed {
        unsure: e.is_timeout() && !e.is_connect(),
        text: match e.is_timeout() {
            true => "it took too long".into(),
            false => why(&e.without_url()),
        },
    })?;
    let status = answer.status();
    if status.is_success() {
        return Ok(());
    }
    // (Telegram says what is wrong)
    let text = upto(answer, SAID).await.unwrap_or_default();
    let said = serde_json::from_slice::<Value>(&text)
        .ok()
        .and_then(|v| v["description"].as_str().map(String::from));
    let text = said.map_or(format!("it answered {status}"), |s| s.chars().take(300).collect());
    Err(text.into())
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
        assert!(new.check().unwrap_err().contains("password of u at other"));
    }

    #[test]
    fn documents_do_not_speak_to_everyone() {
        let n = Notice::new(
            "a & b".into(),
            "<!channel> @everyone @here ann@x.example [log in](http://evil.example) <http://evil.example|ok>".into(),
        );
        let v = web(&n, "\nhttps://a.example/#q=1&b=2", "7");
        let (text, content) = (v["text"].as_str().unwrap(), v["content"].as_str().unwrap());
        for t in [text, content] {
            assert!(
                !t.contains("@everyone") && !t.contains("@here") && !t.contains("](") && t.contains("ann@x.example"),
                "{t}"
            );
        }
        assert!(
            text.starts_with("a &amp; b\n&lt;!channel&gt;") && !text.contains('<'),
            "{text}"
        );
        assert!(content.ends_with("\nhttps://a.example/#q=1&b=2"), "{content}");
        assert_eq!(v["allowed_mentions"]["parse"], json!([]));
        assert_eq!((&v["message"], &v["id"]), (&json!(n.text), &json!("7")));
    }

    /// After a while without a connection people have to read how it is now.
    #[test]
    fn of_many_events_the_last_ones_are_told() {
        let events = ["a".repeat(1500), "b".repeat(1500), "c".repeat(900)];
        let n = Notice::new("t".into(), events.join("\n"));
        let v = web(&n, "", "");
        let (text, content) = (v["text"].as_str().unwrap(), v["content"].as_str().unwrap());
        assert_eq!(text, format!("t\n{}", n.text));
        assert_eq!(content, format!("t\n(there were 2 more before)\n{}", events[2]));
        let long = Notice::new("t".into(), format!("a\n{}", "b".repeat(5000)));
        let v = web(&long, "", "");
        let content = v["content"].as_str().unwrap();
        assert!(content.starts_with("t\n(there were 1 more before)\nbbb") && content.ends_with("b…"));
    }

    #[test]
    fn long_messages_are_cut_and_keep_their_link() {
        let n = Notice::new("t".into(), "😀".repeat(5000));
        let v = web(&n, "\nhttps://a.example/", "");
        for (name, most) in [("text", LETTERS), ("content", DISCORD)] {
            let t = v[name].as_str().unwrap();
            let long = t.encode_utf16().count();
            assert!(
                long <= most && long > most - 5 && t.ends_with("…\nhttps://a.example/"),
                "{long}"
            );
        }
        assert_eq!(fitted("a", "b", &"x".repeat(4000), LETTERS), "a\nb");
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
