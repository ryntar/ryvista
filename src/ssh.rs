//! Databases that are reached through a server: the `ssh` of the system keeps a tunnel to it, with the keys, the names
//! and the known servers its user has already. Nothing of this is read or kept here.
#[cfg(not(unix))]
use std::net::SocketAddr;
#[cfg(unix)]
use std::path::PathBuf;
use std::{
    fmt,
    io::ErrorKind,
    process::Stdio,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
    task::Poll,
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

/// The server as people write it: a name of the settings of ssh, `user@server`, or `user@server:2222`.
#[derive(Clone, Debug, PartialEq)]
pub struct Server {
    /// As ssh takes it, without the port: `me@web`, `me@::1`.
    to: String,
    port: Option<u16>,
}

impl Server {
    pub fn read(text: &str) -> Result<Self, String> {
        let text = text.trim();
        Self::parts(text.strip_prefix("ssh://").unwrap_or(text)).ok_or_else(|| {
            // (what stands before the @ is not repeated when it may be a password)
            let text = text
                .rsplit_once('@')
                .filter(|x| x.0.contains(':'))
                .map_or(text, |x| x.1);
            format!("{text:?} is no server for ssh, write user@server or user@server:2222")
        })
    }

    fn parts(text: &str) -> Option<Self> {
        let (user, host) = text.rsplit_once('@').map_or((None, text), |(u, h)| (Some(u), h));
        // (an address of IPv6 has colons itself: with a port it stands in brackets)
        let (host, port) = match host.strip_prefix('[') {
            Some(rest) => {
                let (host, after) = rest.split_once(']').filter(|x| x.0.contains(':'))?;
                let port = if after.is_empty() {
                    None
                } else {
                    Some(after.strip_prefix(':')?)
                };
                (host, port)
            }
            None if host.matches(':').count() > 1 => (host, None),
            None => host.split_once(':').map_or((host, None), |(h, p)| (h, Some(p))),
        };
        let port = match port {
            Some(p) => Some(
                p.parse()
                    .ok()
                    .filter(|n| *n > 0 && p.bytes().all(|b| b.is_ascii_digit()))?,
            ),
            None => None,
        };
        // (what begins with a dash would be an option of ssh, and that can start programs)
        let plain = |t: &str, more: &str| {
            !t.is_empty() && !t.starts_with('-') && t.chars().all(|c| c.is_alphanumeric() || more.contains(c))
        };
        let fits = text.len() <= 255 && plain(host, "._-%+:") && user.is_none_or(|u| plain(u, "._-@%+"));
        let to = user.map_or(host.into(), |u| format!("{u}@{host}"));
        fits.then_some(Self { to, port })
    }
}

/// What one writes in a terminal to get there.
impl fmt::Display for Server {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.port {
            Some(port) => write!(f, "ssh -p {port} {}", self.to),
            None => write!(f, "ssh {}", self.to),
        }
    }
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

    /// Whoever tidies up the folder for temporary files may take it away while ssh goes on.
    fn there(&self) -> bool {
        self.socket.symlink_metadata().is_ok()
    }

    fn remove(&self) {
        let _ = std::fs::remove_file(&self.socket);
        let _ = std::fs::remove_dir(&self.folder);
    }
}

#[cfg(unix)]
impl Drop for End {
    fn drop(&mut self) {
        self.remove();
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

    fn there(&self) -> bool {
        true
    }

    fn remove(&self) {}
}

/// A running ssh. It ends when this is dropped: who waits for an answer that comes through it keeps it.
pub struct Tunnel {
    ssh: Arc<Mutex<Ssh>>,
    at: Arc<End>,
    said: Arc<Mutex<Said>>,
    server: Server,
    /// Waits for the end of ssh.
    waits: AbortHandle,
}

struct Ssh {
    child: Child,
    guard: Option<Child>,
    ended: bool,
}

impl Ssh {
    /// Its number may soon be that of another program: nobody may remember it any longer.
    fn is_over(&mut self, at: &End) {
        (self.ended, self.guard) = (true, None);
        at.remove();
    }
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

    /// Why there is no connection. Behind another server the last line says only that the connection was closed, and the
    /// reason stands before it.
    fn why(&self) -> Option<String> {
        let lines: Vec<&str> = self.text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        let known = (KNOWN.iter()).find_map(|(said, _)| lines.iter().rfind(|l| l.contains(said)));
        match known {
            Some(line) => Some(line.to_string()),
            None => (!lines.is_empty()).then(|| lines[lines.len().saturating_sub(3)..].join(" ")),
        }
    }
}

/// What ssh says, and what helps.
const KNOWN: [(&str, &str); 2] = [
    (
        "Host key verification failed",
        "This computer does not know the server yet, or its key has changed. Open it once in a terminal and answer the question",
    ),
    (
        "Permission denied",
        "ssh needs a key it can use without asking: in its agent, or one without a passphrase. Try it in a terminal",
    ),
];

/// What is known of the tunnel of a database. `T` is made for each new one.
pub struct Way<T> {
    server: Server,
    /// The database as the server sees it, `localhost:9200`.
    to: String,
    now: Arc<tokio::sync::Mutex<Now<T>>>,
    /// What opens a tunnel right now.
    opening: Mutex<Option<AbortHandle>>,
    closed: Arc<AtomicBool>,
}

enum Now<T> {
    None,
    Open(Arc<Tunnel>, Arc<T>),
    /// When, why, and how long nobody tries again.
    Failed(Instant, String, Duration),
}

impl<T: Send + Sync + 'static> Way<T> {
    pub fn new(server: Server, to: String) -> Self {
        Self {
            server,
            to,
            now: Arc::new(tokio::sync::Mutex::new(Now::None)),
            opening: Mutex::default(),
            closed: Arc::default(),
        }
    }

    /// The open tunnel, and what was made for it. Opens one when there is none, or when the last one broke. That is no matter
    /// of the request that came first: it may be given up, and the next one finds what came of it.
    pub async fn open(
        &self,
        make: impl FnOnce(&End) -> Result<T, String> + Send + 'static,
    ) -> Result<(Arc<Tunnel>, Arc<T>), String> {
        let mut now = self.now.clone().lock_owned().await;
        let mut wait = AGAIN;
        match &*now {
            Now::Open(t, made) => {
                if t.runs() && t.at.there() {
                    return Ok((t.clone(), made.clone()));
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
                Ok(t) => make(&t.at).map(|made| (Arc::new(t), Arc::new(made))),
                Err(e) => Err(e),
            };
            match opened {
                Ok(_) if closed.load(Ordering::SeqCst) => Err("Ryvista ends".into()),
                Ok((t, made)) => {
                    *now = Now::Open(t.clone(), made.clone());
                    Ok((t, made))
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

    /// The end of the program.
    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        if let Some(task) = self.opening.lock().unwrap().take() {
            task.abort();
        }
        if let Ok(mut now) = self.now.try_lock() {
            if let Now::Open(t, _) = &*now {
                t.end();
            }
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

/// Waits for the end of ssh, whether anyone asks for the database or not.
async fn wait(ssh: Weak<Mutex<Ssh>>, at: Arc<End>) {
    std::future::poll_fn(|cx| {
        let Some(ssh) = ssh.upgrade() else {
            return Poll::Ready(());
        };
        let mut ssh = ssh.lock().unwrap();
        // (what it waits with is kept in the child, and not in this future)
        if std::pin::pin!(ssh.child.wait()).poll(cx).is_pending() {
            return Poll::Pending;
        }
        ssh.is_over(&at);
        Poll::Ready(())
    })
    .await;
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        self.waits.abort();
        self.at.remove();
    }
}

impl Tunnel {
    fn runs(&self) -> bool {
        let mut ssh = self.ssh.lock().unwrap();
        if !ssh.ended && !matches!(ssh.child.try_wait(), Ok(None)) {
            ssh.is_over(&self.at);
        }
        !ssh.ended
    }

    /// Also when someone still waits for an answer.
    fn end(&self) {
        let _ = self.ssh.lock().unwrap().child.start_kill();
        self.at.remove();
    }

    /// What ssh said of a request that got no answer: whether the server reaches the database is only known to it.
    pub async fn said(&self) -> Option<String> {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let ended = !self.runs();
        let said = self.said.lock().unwrap();
        let fresh = said.at.is_some_and(|at| at.elapsed() < Duration::from_secs(2));
        // (it also speaks of other things, like the tunnels of its own settings)
        let failed = || said.text.lines().map(str::trim).rfind(|l| l.contains("open failed"));
        let text = match ended {
            true => said.why(),
            false => failed().map(Into::into),
        };
        text.filter(|_| fresh).map(|l| format!("{}: {l}", self.server))
    }

    async fn open(server: &Server, to: &str) -> Result<Self, String> {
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

    async fn start(server: &Server, to: &str, knows: bool) -> Result<Self, String> {
        let at = Arc::new(End::new().await?);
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
        if let Some(port) = server.port {
            command.args(["-p", &port.to_string()]);
        }
        command.args(["--", &server.to]);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        command.kill_on_drop(true);
        // (what stands above does not reach the ssh that goes to a server in between. In a session of its own no one finds the
        // terminal of this program, and no window opens either)
        command.env("SSH_ASKPASS_REQUIRE", "never").env_remove("SSH_ASKPASS");
        alone(&mut command);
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
        let ssh = Arc::new(Mutex::new(Ssh {
            guard: guard(&child, &at),
            child,
            ended: false,
        }));
        let tunnel = Self {
            waits: tokio::spawn(wait(Arc::downgrade(&ssh), at.clone())).abort_handle(),
            ssh,
            at,
            said,
            server: server.clone(),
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
                return Err(explain(
                    server,
                    &said.why().unwrap_or("it ended and did not say why".into()),
                ));
            }
            if tunnel.at.ready(&tunnel.said).await && tunnel.runs() {
                return Ok(tunnel);
            }
            if Instant::now() > end {
                let said = tunnel.said.lock().unwrap();
                let why = said.why().map(|l| format!(": {l}")).unwrap_or_default();
                return Err(format!("{server}: no connection after {} seconds{why}", OPEN.as_secs()));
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

fn explain(server: &Server, said: &str) -> String {
    match KNOWN.iter().find(|(known, _)| said.contains(known)) {
        Some((_, what)) => format!("{server}: {said} {what}: {server}"),
        None => format!("{server}: {said}"),
    }
}

/// Begins the program in a session of its own, which has no terminal.
#[cfg(unix)]
fn alone(command: &mut Command) {
    // SAFETY: between fork and exec this asks the system for one thing, and touches no memory
    unsafe { command.pre_exec(|| rustix::process::setsid().map(drop).map_err(Into::into)) };
}

#[cfg(not(unix))]
fn alone(_: &mut Command) {}

/// Nothing can be done any more when this program is killed, and ssh would go on for ever. So a small process waits for the
/// end of its input, which comes with the end of this program however that happens.
#[cfg(unix)]
fn guard(of: &Child, at: &End) -> Option<Child> {
    let mut command = Command::new("/bin/sh");
    // (Ctrl+C in the terminal ends everything that runs there, and this has to be the last)
    alone(&mut command);
    command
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

/// Windows ends what belongs to a job with the last one who holds the job, and that is this program.
#[cfg(windows)]
fn guard(of: &Child, _: &End) -> Option<Child> {
    static JOB: std::sync::OnceLock<Option<std::os::windows::io::OwnedHandle>> = std::sync::OnceLock::new();
    if let Some(job) = JOB.get_or_init(job) {
        belongs(of, job);
    }
    None
}

#[cfg(windows)]
fn job() -> Option<std::os::windows::io::OwnedHandle> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::System::JobObjects::{
        CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectExtendedLimitInformation, SetInformationJobObject,
    };
    // SAFETY: the handle is looked at before it is used, and what is written is as long as it says
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return None;
        }
        let job = OwnedHandle::from_raw_handle(job);
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let done = SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        );
        (done != 0).then_some(job)
    }
}

#[cfg(windows)]
fn belongs(child: &Child, job: &std::os::windows::io::OwnedHandle) -> bool {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
    let Some(process) = child.raw_handle() else {
        return false;
    };
    // SAFETY: both handles are open as long as their owners are borrowed
    unsafe { AssignProcessToJobObject(job.as_raw_handle(), process) != 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn servers() {
        for (text, to) in [
            (" web ", "ssh web"),
            ("me@web.example.com", "ssh me@web.example.com"),
            ("me@web:2222", "ssh -p 2222 me@web"),
            ("ssh://me@web:2222", "ssh -p 2222 me@web"),
            ("me@corp.example@web", "ssh me@corp.example@web"),
            // (ssh itself takes no brackets)
            ("me@[::1]:2222", "ssh -p 2222 me@::1"),
            ("me@[::1]", "ssh me@::1"),
            ("me@fe80::1%en0", "ssh me@fe80::1%en0"),
        ] {
            assert_eq!(Server::read(text).unwrap().to_string(), to);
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
            "me@web:",
            "me@web:0",
            "me@web:+22",
            "me@web:99999",
            "me@[::1",
            "me@[::1]2222",
            "me@[web]:22",
            "@web",
        ] {
            assert!(Server::read(text).is_err(), "{text:?}");
        }
        let e = Server::read("me:geheim@web").unwrap_err();
        assert!(e.contains("web") && !e.contains("geheim"), "{e}");
    }

    #[test]
    fn last_words() {
        let web = Server::read("me@web:2222").unwrap();
        let why = |text: &str| {
            let s = Said {
                text: text.into(),
                ..Said::default()
            };
            s.why().map(|w| explain(&web, &w))
        };
        assert_eq!(why("\r\n"), None);
        // (behind another server the reason is not in the last line)
        let closed = "Connection closed by UNKNOWN port 65535\r\n";
        for (said, what) in [
            ("me@web: Permission denied (publickey).", "needs a key"),
            ("Host key verification failed.", "does not know the server"),
        ] {
            let text = why(&format!("Welcome\r\n{said}\r\n{closed}\r\n")).unwrap();
            assert!(text.contains(said) && text.contains(what), "{text}");
            assert!(text.ends_with(": ssh -p 2222 me@web"), "{text}");
        }
        let text = why(&format!("a\nkex_exchange: no\nsecond\n{closed}")).unwrap();
        assert!(
            text.contains("no second Connection closed") && !text.contains("a kex"),
            "{text}"
        );
    }

    /// The system ends what belongs to a job with the one who holds it.
    #[cfg(windows)]
    #[tokio::test]
    async fn nothing_is_left_on_windows() {
        let job = job().unwrap();
        let mut long = Command::new("ping")
            .args(["-n", "60", "127.0.0.1"])
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        assert!(belongs(&long, &job));
        assert!(long.try_wait().unwrap().is_none());
        drop(job);
        tokio::time::timeout(Duration::from_secs(5), long.wait())
            .await
            .unwrap()
            .unwrap();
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
        assert!(said.why().unwrap().ends_with("port: 5695"));
    }
}
