//! Databases that are reached through a server: the `ssh` of the system keeps a tunnel to it, with the keys, the names
//! and the known servers its user has already. Nothing of this is read or kept here.
#[cfg(not(unix))]
use std::net::SocketAddr;
#[cfg(unix)]
use std::path::PathBuf;
use std::{
    io::ErrorKind,
    process::Stdio,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::{Child, Command},
    task::AbortHandle,
};

/// So long a tunnel may take to open: a server behind another one needs some seconds.
const OPEN: Duration = Duration::from_secs(20);
/// After a failure everyone is told the same for a while: a page asks several things at once. Each failure after another
/// doubles it, up to a minute: servers shut out who knocks too often.
const AGAIN: Duration = Duration::from_secs(3);
const AGAIN_MOST: Duration = Duration::from_secs(60);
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

/// The end of a tunnel on this computer: a socket in a folder of its own, where no other user gets in and no other program
/// can be in its place.
#[cfg(unix)]
pub struct End {
    folder: PathBuf,
    pub socket: PathBuf,
}

#[cfg(unix)]
impl End {
    async fn new() -> Result<Self, String> {
        use std::{fs::DirBuilder, os::unix::fs::DirBuilderExt};
        let usual = std::env::temp_dir();
        // (the path of a socket has room for about 100 bytes, and ssh gives a meaning to `%`, `$` and `:`)
        let plain = |t: &str| t.len() <= 64 && t.chars().all(|c| c.is_ascii_alphanumeric() || "/._-+".contains(c));
        let fits = usual.is_absolute() && usual.to_str().is_some_and(plain);
        let folder = if fits { usual } else { "/tmp".into() };
        let folder = folder.join(format!("ryvista-{}", &crate::random()[..16]));
        // (this fails when there is something of this name)
        let made = DirBuilder::new().mode(0o700).create(&folder);
        made.map_err(|e| format!("{}: {e}", folder.display()))?;
        let socket = folder.join("s");
        Ok(Self { folder, socket })
    }

    fn forward(&self, to: &str) -> String {
        format!("{}:{to}", self.socket.display())
    }

    async fn ready(&self, _: &Mutex<Said>) -> bool {
        tokio::net::UnixStream::connect(&self.socket).await.is_ok()
    }
}

#[cfg(unix)]
impl Drop for End {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.socket);
        let _ = std::fs::remove_dir(&self.folder);
    }
}

/// The ssh of Windows can only open a port.
#[cfg(not(unix))]
pub struct End {
    pub port: SocketAddr,
}

#[cfg(not(unix))]
impl End {
    async fn new() -> Result<Self, String> {
        let free = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await;
        let port = free.and_then(|l| l.local_addr()).map_err(|e| e.to_string())?;
        Ok(Self { port })
    }

    fn forward(&self, to: &str) -> String {
        format!("{}:{to}", self.port)
    }

    /// Only ssh itself can say that the port is its own: another program may have been faster, and would get the password.
    async fn ready(&self, said: &Mutex<Said>) -> bool {
        said.lock().unwrap().listens.contains(&self.port.port())
    }
}

/// A running ssh. It ends when this is dropped.
pub struct Tunnel {
    child: Child,
    _guard: Option<Child>,
    at: End,
    said: Arc<Mutex<Said>>,
}

#[derive(Default)]
struct Said {
    text: String,
    at: Option<Instant>,
    /// The port it wants to open on this computer, and those that it has.
    tries: Option<u16>,
    #[cfg_attr(unix, allow(dead_code))]
    listens: Vec<u16>,
}

impl Said {
    fn add(&mut self, line: &str) {
        if let Some(note) = line.strip_prefix("debug1: ") {
            // (the first line comes before it tries, and only the second one says that it has the port)
            if let Some(port) = note.strip_prefix("Local forwarding listening on 127.0.0.1 port ") {
                self.tries = port.trim().trim_end_matches('.').parse().ok();
            } else if note.starts_with("channel ") && note.contains(": new ") && note.contains("port listener") {
                self.listens.extend(self.tries.take());
            }
            return;
        }
        self.tries = None;
        if line.trim().is_empty() {
            return;
        }
        self.text.push_str(line);
        if self.text.len() > SAID {
            let from = (self.text.len() - SAID / 2..).find(|&i| self.text.is_char_boundary(i));
            self.text.drain(..from.unwrap_or(0));
        }
        self.at = Some(Instant::now());
    }

    fn last(&self) -> Option<&str> {
        self.text.lines().map(str::trim).rfind(|l| !l.is_empty())
    }
}

/// What is known of the tunnel of a database. `T` is made for each new one.
pub struct Way<T> {
    server: String,
    /// The database as the server sees it, `localhost:9200`.
    to: String,
    now: Arc<tokio::sync::Mutex<Now<T>>>,
    /// What opens a tunnel right now.
    opening: Mutex<Option<AbortHandle>>,
    closed: Arc<AtomicBool>,
}

enum Now<T> {
    None,
    Open(Box<Tunnel>, Arc<T>),
    /// When, why, and how long nobody tries again.
    Failed(Instant, String, Duration),
}

impl<T: Send + Sync + 'static> Way<T> {
    pub fn new(server: String, to: String) -> Self {
        Self {
            server,
            to,
            now: Arc::new(tokio::sync::Mutex::new(Now::None)),
            opening: Mutex::default(),
            closed: Arc::default(),
        }
    }

    /// What was made for the open tunnel. Opens one when there is none, or when the last one broke. That is no matter of the
    /// request that came first: it may be given up, and the next one finds what came of it.
    pub async fn open(&self, make: impl FnOnce(&End) -> Result<T, String> + Send + 'static) -> Result<Arc<T>, String> {
        let mut now = self.now.clone().lock_owned().await;
        let mut wait = AGAIN;
        match &mut *now {
            Now::Open(t, made) => {
                if t.runs() {
                    return Ok(made.clone());
                }
            }
            Now::Failed(at, why, wait) if at.elapsed() < *wait => return Err(why.clone()),
            Now::Failed(_, _, last) => wait = (*last * 2).min(AGAIN_MOST),
            Now::None => {}
        }
        *now = Now::None;
        let (server, to, closed) = (self.server.clone(), self.to.clone(), self.closed.clone());
        let task = tokio::spawn(async move {
            let opened = match Tunnel::open(&server, &to).await {
                Ok(t) => make(&t.at).map(|made| (t, Arc::new(made))),
                Err(e) => Err(e),
            };
            match opened {
                Ok(_) if closed.load(Ordering::SeqCst) => Err("Ryvista ends".into()),
                Ok((t, made)) => {
                    *now = Now::Open(t.into(), made.clone());
                    Ok(made)
                }
                Err(e) => {
                    *now = Now::Failed(Instant::now(), e.clone(), wait);
                    Err(e)
                }
            }
        });
        *self.opening.lock().unwrap() = Some(task.abort_handle());
        task.await
            .unwrap_or_else(|_| Err("This database was changed or closed".into()))
    }

    /// What ssh said of a request that got no answer: whether the server reaches the database is only known to it.
    pub async fn said(&self) -> Option<String> {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let mut now = self.now.lock().await;
        let Now::Open(t, _) = &mut *now else { return None };
        let ended = !t.runs();
        let said = t.said.lock().unwrap();
        let fresh = said.at.is_some_and(|at| at.elapsed() < Duration::from_secs(2));
        // (it also speaks of other things, like the tunnels of its own settings)
        said.last()
            .filter(|l| fresh && (ended || l.contains("open failed")))
            .map(|l| format!("{}: {l}", self.server))
    }

    /// The end of the program.
    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        if let Some(task) = self.opening.lock().unwrap().take() {
            task.abort();
        }
        if let Ok(mut now) = self.now.try_lock() {
            *now = Now::None;
        }
    }
}

/// Nobody can ask for it any longer: what is being opened would be for nobody.
impl<T> Drop for Way<T> {
    fn drop(&mut self) {
        if let Some(task) = self.opening.lock().unwrap().take() {
            task.abort();
        }
    }
}

/// The ssh of this computer is older than this setting (OpenSSH 8.7), and would not start with it.
static OLD: AtomicBool = AtomicBool::new(false);
const FORKS: &str = "ForkAfterAuthentication=no";

impl Tunnel {
    fn runs(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    async fn open(server: &str, to: &str) -> Result<Self, String> {
        let knows = !OLD.load(Ordering::Relaxed);
        let opened = Self::start(server, to, knows).await;
        match &opened {
            Err(e) if knows && unknown(e) => {
                OLD.store(true, Ordering::Relaxed);
                Self::start(server, to, false).await
            }
            _ => opened,
        }
    }

    async fn start(server: &str, to: &str, knows: bool) -> Result<Self, String> {
        let at = End::new().await?;
        let mut command = Command::new("ssh");
        command.args(["-N", "-T", "-L", &at.forward(to)]);
        for option in [
            // (there is nobody to ask for a password or about an unknown server)
            "BatchMode=yes",
            // (its settings may have tunnels of their own, and those are open already when its user is on that server)
            "ExitOnForwardFailure=no",
            "ClearAllForwardings=no",
            // (on Windows what is said about the port is needed)
            if cfg!(unix) { "LogLevel=INFO" } else { "LogLevel=DEBUG1" },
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
        if knows {
            // (else it would go on by itself, without this program)
            command.args(["-o", FORKS]);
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
            _guard: guard(&child, &at),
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
                if knows && unknown(&said.text) {
                    return Err(said.text.clone());
                }
                return Err(explain(server, said.last().unwrap_or("ssh ended and did not say why")));
            }
            if tunnel.at.ready(&tunnel.said).await && tunnel.runs() {
                return Ok(tunnel);
            }
            if Instant::now() > end {
                let said = tunnel.said.lock().unwrap();
                let why = said.last().map(|l| format!(": {l}")).unwrap_or_default();
                return Err(format!(
                    "ssh {server}: no connection after {} seconds{why}",
                    OPEN.as_secs()
                ));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

/// Keeps the last of what ssh writes, and never lets it wait.
async fn listen(mut from: impl AsyncRead + Unpin, said: Arc<Mutex<Said>>) {
    let (mut piece, mut line) = ([0u8; 1024], Vec::new());
    while let Ok(n @ 1..) = from.read(&mut piece).await {
        for part in piece[..n].split_inclusive(|&b| b == b'\n') {
            line.extend_from_slice(part);
            if line.ends_with(b"\n") || line.len() > SAID / 2 {
                said.lock().unwrap().add(&String::from_utf8_lossy(&line));
                line.clear();
            }
        }
    }
    said.lock().unwrap().add(&String::from_utf8_lossy(&line));
}

/// Whether ssh says that it does not know the setting it got from here.
fn unknown(said: &str) -> bool {
    said.to_ascii_lowercase()
        .contains("bad configuration option: forkafterauthentication")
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
fn guard(of: &Child, at: &End) -> Option<Child> {
    Command::new("/bin/sh")
        .args([
            "-c",
            "read _; kill \"$0\"; rm -f \"$1/s\"; rmdir \"$1\"",
            &of.id()?.to_string(),
        ])
        .arg(&at.folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()
}

#[cfg(not(unix))]
fn guard(_: &Child, _: &End) -> Option<Child> {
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
        listen("so\n".repeat(10_000).as_bytes(), said.clone()).await;
        assert!(said.lock().unwrap().text.len() <= SAID);
    }

    /// What Windows waits for.
    #[tokio::test]
    async fn whose_port_it_is() {
        let said = Arc::new(Mutex::new(Said::default()));
        let text = "debug1: Local connections to 127.0.0.1:5001 forwarded to remote address localhost:9200\r\n\
                    debug1: Local forwarding listening on 127.0.0.1 port 5001.\r\n\
                    debug1: channel 0: new port-listener [port listener] (inactive timeout: 0.000000)\r\n\
                    debug1: Local forwarding listening on 127.0.0.1 port 5695.\r\n\
                    bind [127.0.0.1]:5695: Address already in use\r\n\
                    debug1: Local forwarding listening on ::1 port 5002.\r\n\
                    debug1: channel 1: new [port listener]\r\n\
                    channel_setup_fwd_listener_tcpip: cannot listen to port: 5695\r\n";
        listen(text.as_bytes(), said.clone()).await;
        let said = said.lock().unwrap();
        assert_eq!(said.listens, [5001]);
        assert!(said.last().unwrap().ends_with("port: 5695"));
    }
}
