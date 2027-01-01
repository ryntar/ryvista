//! Databases that are reached through a server: the `ssh` of the system keeps a tunnel to it, with the keys, the names
//! and the known servers its user has already. Nothing of this is read or kept here.
use std::{
    io::ErrorKind,
    net::{Ipv4Addr, SocketAddr},
    process::Stdio,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use tokio::{
    io::{AsyncRead, AsyncReadExt},
    net::{TcpListener, TcpStream},
    process::{Child, Command},
};

/// So long a tunnel may take to open: a server behind another one needs some seconds.
const OPEN: Duration = Duration::from_secs(20);
/// After a failure everyone is told the same for a while: a page asks several things at once.
const AGAIN: Duration = Duration::from_secs(3);
/// What ssh says is kept up to here.
const SAID: usize = 4 << 10;

/// The server as `ssh` is told: a name of its settings, `user@server`, or `ssh://user@server:2222`.
pub fn server(text: &str) -> Result<String, String> {
    let text = text.trim();
    let plain = |c: char| c.is_alphanumeric() || "._-@:/[]%+".contains(c);
    // (what begins with a dash would be an option of ssh, and that can start programs)
    if text.is_empty() || text.len() > 255 || text.starts_with('-') || !text.chars().all(plain) {
        return Err(format!(
            "{text:?} is no server for ssh, write user@server or user@server:2222"
        ));
    }
    let bare = text.strip_prefix("ssh://").unwrap_or(text);
    let host = bare.rsplit_once('@').map_or(bare, |x| x.1);
    if host.is_empty() || host.starts_with('-') || bare.starts_with(['-', '@']) || bare.contains('/') {
        return Err(format!(
            "{text:?} is no server for ssh, write user@server or user@server:2222"
        ));
    }
    // (ssh takes a port only in this form; more than one colon is an address of IPv6)
    let port = (host.split_once(':')).is_some_and(|(_, p)| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()));
    Ok(if port || host.contains("]:") {
        format!("ssh://{bare}")
    } else {
        text.to_string()
    })
}

/// A running ssh. It ends when this is dropped.
pub struct Tunnel {
    child: Child,
    _guard: Option<Child>,
    /// The end of it on this computer.
    pub at: SocketAddr,
    said: Arc<Mutex<Said>>,
}

#[derive(Default)]
struct Said {
    text: String,
    at: Option<Instant>,
}

impl Said {
    fn last(&self) -> Option<&str> {
        self.text.lines().map(str::trim).rfind(|l| !l.is_empty())
    }
}

/// What is known of the tunnel of a database. `T` is made for each new one.
pub struct Way<T> {
    server: String,
    /// The database as the server sees it, `localhost:9200`.
    to: String,
    now: tokio::sync::Mutex<Now<T>>,
}

enum Now<T> {
    None,
    Open(Box<Tunnel>, Arc<T>),
    Failed(Instant, String),
}

impl<T> Way<T> {
    pub fn new(server: String, to: String) -> Self {
        let now = tokio::sync::Mutex::new(Now::None);
        Self { server, to, now }
    }

    /// What was made for the open tunnel. Opens one when there is none, or when the last one broke.
    pub async fn open(&self, make: impl FnOnce(SocketAddr) -> Result<T, String>) -> Result<Arc<T>, String> {
        let mut now = self.now.lock().await;
        match &mut *now {
            Now::Open(t, made) => {
                if t.runs() {
                    return Ok(made.clone());
                }
            }
            Now::Failed(at, why) if at.elapsed() < AGAIN => return Err(why.clone()),
            _ => {}
        }
        *now = Now::None;
        let opened = match Tunnel::open(&self.server, &self.to).await {
            Ok(t) => make(t.at).map(|made| (t, Arc::new(made))),
            Err(e) => Err(e),
        };
        match opened {
            Ok((t, made)) => {
                *now = Now::Open(t.into(), made.clone());
                Ok(made)
            }
            Err(e) => {
                *now = Now::Failed(Instant::now(), e.clone());
                Err(e)
            }
        }
    }

    /// What ssh said of a request that got no answer: whether the server reaches the database is only known to it.
    pub async fn said(&self) -> Option<String> {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let now = self.now.lock().await;
        let Now::Open(t, _) = &*now else { return None };
        let said = t.said.lock().unwrap();
        let fresh = said.at.is_some_and(|at| at.elapsed() < Duration::from_secs(2));
        said.last().filter(|_| fresh).map(|l| format!("{}: {l}", self.server))
    }

    /// The end of the program.
    pub fn close(&self) {
        if let Ok(mut now) = self.now.try_lock() {
            *now = Now::None;
        }
    }
}

impl Tunnel {
    fn runs(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    async fn open(server: &str, to: &str) -> Result<Self, String> {
        // (the system says which port is free; should another program be faster, ssh ends and says so)
        let free = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await;
        let at = free.and_then(|l| l.local_addr()).map_err(|e| e.to_string())?;
        let mut command = Command::new("ssh");
        command.args(["-N", "-T", "-L", &format!("{at}:{to}")]);
        for option in [
            // (there is nobody to ask for a password or about an unknown server)
            "BatchMode=yes",
            "ExitOnForwardFailure=yes",
            "ConnectTimeout=10",
            // a broken connection ends in half a minute, and the next request opens a new one
            "ServerAliveInterval=10",
            "ServerAliveCountMax=2",
            // (shared connections of its user would live on without this process)
            "ControlMaster=no",
            "ControlPath=none",
            "PermitLocalCommand=no",
            "RemoteCommand=none",
        ] {
            command.args(["-o", option]);
        }
        command.args(["--", server]);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        command.kill_on_drop(true);
        #[cfg(windows)]
        command.creation_flags(0x0800_0000); // (CREATE_NO_WINDOW)
        let mut child = command.spawn().map_err(|e| match e.kind() {
            ErrorKind::NotFound => {
                "there is no program \"ssh\" here, and Ryvista needs it to get to this database".into()
            }
            _ => format!("ssh does not start: {e}"),
        })?;
        let said = Arc::new(Mutex::new(Said::default()));
        let mut listening = tokio::spawn(listen(child.stderr.take().expect("it was asked for"), said.clone()));
        let mut tunnel = Self {
            _guard: guard(&child),
            child,
            at,
            said,
        };
        let end = Instant::now() + OPEN;
        loop {
            if !tunnel.runs() {
                // (its last words may still be on the way)
                let _ = tokio::time::timeout(Duration::from_secs(1), &mut listening).await;
                let said = tunnel.said.lock().unwrap();
                return Err(explain(server, said.last().unwrap_or("ssh ended and did not say why")));
            }
            if TcpStream::connect(at).await.is_ok() && tunnel.runs() {
                return Ok(tunnel);
            }
            if Instant::now() > end {
                return Err(format!("ssh {server}: no connection after {} seconds", OPEN.as_secs()));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

/// Keeps the last of what ssh writes, and never lets it wait.
async fn listen(mut from: impl AsyncRead + Unpin, said: Arc<Mutex<Said>>) {
    let mut piece = [0u8; 1024];
    while let Ok(n @ 1..) = from.read(&mut piece).await {
        let mut s = said.lock().unwrap();
        s.text.push_str(&String::from_utf8_lossy(&piece[..n]));
        if s.text.len() > SAID {
            let from = (s.text.len() - SAID / 2..).find(|&i| s.text.is_char_boundary(i));
            s.text.drain(..from.unwrap_or(0));
        }
        s.at = Some(Instant::now());
    }
}

fn explain(server: &str, said: &str) -> String {
    let what = if said.contains("Host key verification failed") {
        "This computer does not know the server yet, or its key has changed. Open it once in a terminal and answer the question"
    } else if said.contains("Permission denied") {
        "ssh needs a key it can use without asking: in its agent, or one without a passphrase. Try it in a terminal"
    } else {
        return format!("ssh {server}: {said}");
    };
    format!("ssh {server}: {said} {what}: ssh {server}")
}

/// Nothing can be done any more when this program is killed, and ssh would go on for ever. So a small process waits for the
/// end of its input, which comes with the end of this program however that happens.
#[cfg(unix)]
fn guard(of: &Child) -> Option<Child> {
    Command::new("/bin/sh")
        .args(["-c", "read _; kill \"$0\"", &of.id()?.to_string()])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()
}

#[cfg(not(unix))]
fn guard(_: &Child) -> Option<Child> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn servers() {
        for (text, to) in [
            (" web ", "web"),
            ("me@web.example.com", "me@web.example.com"),
            ("me@web:2222", "ssh://me@web:2222"),
            ("ssh://me@web:2222", "ssh://me@web:2222"),
            ("me@[::1]:2222", "ssh://me@[::1]:2222"),
            ("me@fe80::1%en0", "me@fe80::1%en0"),
        ] {
            assert_eq!(server(text).as_deref(), Ok(to));
        }
        for text in [
            "",
            "-oProxyCommand=x",
            "me@-oProxyCommand=x",
            "ssh://-oProxyCommand=x",
            "a b",
            "a;b",
            "$(a)",
            "a`b`",
            "a/b",
            "@",
            "me@",
            "a\nb",
        ] {
            assert!(server(text).is_err(), "{text:?}");
        }
    }

    #[test]
    fn last_words() {
        let mut s = Said::default();
        assert_eq!(s.last(), None);
        s.text = "Welcome\r\nPermission denied (publickey).\r\n\r\n".into();
        assert_eq!(s.last(), Some("Permission denied (publickey)."));
        assert!(explain("web", s.last().unwrap()).contains("terminal: ssh web"));
    }

    #[tokio::test]
    async fn what_it_says_is_bounded() {
        let said = Arc::new(Mutex::new(Said::default()));
        listen("длинно ".repeat(10_000).as_bytes(), said.clone()).await;
        assert!(said.lock().unwrap().text.len() <= SAID);
    }
}
