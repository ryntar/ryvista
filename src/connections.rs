//! The connections of browsers. One that says nothing is closed, and there are never more than this program has room for: else
//! a few silent ones would keep everyone else out.
use std::{
    io,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll, ready},
    time::Duration,
};

use axum::{Router, body::Body, extract::Request};
use futures_util::{Stream, StreamExt};
use hyper::server::conn::http1;
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    server::graceful::GracefulShutdown,
    service::TowerToHyperService,
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::{TcpListener, TcpStream},
    sync::Semaphore,
    time::{Instant, Sleep, sleep, timeout},
};

/// So long a browser may take to say what it wants, also after the answer before.
const SILENT: Duration = Duration::from_secs(20);
/// With each so many bytes that come or go a browser gets another second: who sends one letter at a time is no better than who
/// says nothing.
const PER_SECOND: u64 = 1 << 10;
/// Requests that still run at the end are not waited for any longer than this.
const END: Duration = Duration::from_secs(3);
const MOST: u64 = 1024;

/// Half of the files this program may have open: the databases, the logs and the alerts need some too.
fn most() -> usize {
    #[cfg(unix)]
    let most = rustix::process::getrlimit(rustix::process::Resource::Nofile)
        .current
        .map_or(MOST, |n| (n / 2).clamp(8, MOST));
    #[cfg(not(unix))]
    let most = MOST;
    most as usize
}

/// How long a browser may be waited for now: never longer than at the beginning. What the database needs for an answer does not count.
struct Pace {
    most: Duration,
    /// It is over then. Only while something is waited for.
    over: Pin<Box<Sleep>>,
    since: Option<Instant>,
    left: Duration,
}

impl Pace {
    fn new(silent: Duration) -> Self {
        Self {
            most: silent,
            over: Box::pin(sleep(silent)),
            since: None,
            left: silent,
        }
    }

    /// Nothing moves. Ready: for too long.
    fn stands(&mut self, cx: &mut Context<'_>) -> Poll<()> {
        if self.since.is_none() {
            let now = Instant::now();
            self.since = Some(now);
            self.over.as_mut().reset(now + self.left);
        }
        self.over.as_mut().poll(cx)
    }

    fn moves(&mut self, bytes: usize) {
        if let Some(since) = self.since.take() {
            self.left = self.left.saturating_sub(since.elapsed());
        }
        let more = Duration::from_secs_f64(bytes as f64 / PER_SECOND as f64);
        self.left = (self.left + more).min(self.most);
    }
}

fn too_long() -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, "The browser says nothing any longer")
}

/// A connection that is closed when the browser does not read what it asked for.
struct Read {
    stream: TcpStream,
    pace: Pace,
}

impl AsyncRead for Read {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl Read {
    fn paced(&mut self, cx: &mut Context<'_>, written: Poll<io::Result<usize>>) -> Poll<io::Result<usize>> {
        match written {
            Poll::Ready(n) => {
                self.pace.moves(*n.as_ref().unwrap_or(&0));
                Poll::Ready(n)
            }
            Poll::Pending => {
                ready!(self.pace.stands(cx));
                Poll::Ready(Err(too_long()))
            }
        }
    }
}

impl AsyncWrite for Read {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        let written = Pin::new(&mut self.stream).poll_write(cx, buf);
        self.paced(cx, written)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        let written = Pin::new(&mut self.stream).poll_write_vectored(cx, bufs);
        self.paced(cx, written)
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

/// The body of a request, which ends with an error when the rest of it does not come.
fn in_time(request: Request, silent: Duration) -> Request {
    request.map(|body| {
        let (mut body, mut pace) = (body.into_data_stream(), Pace::new(silent));
        Body::from_stream(
            futures_util::stream::poll_fn(move |cx| {
                let next = Pin::new(&mut body).poll_next(cx);
                match next {
                    Poll::Ready(next) => {
                        pace.moves(next.as_ref().and_then(|b| Some(b.as_ref().ok()?.len())).unwrap_or(0));
                        Poll::Ready(next)
                    }
                    Poll::Pending => {
                        ready!(pace.stands(cx));
                        Poll::Ready(Some(Err(axum::Error::new(too_long()))))
                    }
                }
            })
            .fuse(),
        )
    })
}

pub async fn run(listener: TcpListener, router: Router, stop: impl Future<Output = ()>) {
    take(listener, router, stop, most(), SILENT).await;
}

async fn take(listener: TcpListener, router: Router, stop: impl Future<Output = ()>, most: usize, silent: Duration) {
    let router = router.layer(axum::middleware::map_request(move |r: Request| async move {
        in_time(r, silent)
    }));
    let places = Arc::new(Semaphore::new(most));
    let graceful = GracefulShutdown::new();
    let mut stop = std::pin::pin!(stop);
    let mut http = http1::Builder::new();
    http.timer(TokioTimer::new()).header_read_timeout(silent);
    loop {
        let (place, stream) = tokio::select! {
            next = async {
                let place = places.clone().acquire_owned().await.expect("it is never closed");
                (place, accepted(&listener).await)
            } => next,
            () = &mut stop => break,
        };
        let stream = Read {
            stream,
            pace: Pace::new(silent),
        };
        let served = http.serve_connection(TokioIo::new(stream), TowerToHyperService::new(router.clone()));
        let served = graceful.watch(served);
        tokio::spawn(async move {
            // (a browser that went away is no error)
            let _ = served.await;
            drop(place);
        });
    }
    drop(listener);
    let _ = timeout(END, graceful.shutdown()).await;
}

async fn accepted(listener: &TcpListener) -> TcpStream {
    use io::ErrorKind::{ConnectionAborted, ConnectionRefused, ConnectionReset};
    loop {
        match listener.accept().await {
            Ok((stream, _)) => return stream,
            Err(e) if matches!(e.kind(), ConnectionAborted | ConnectionRefused | ConnectionReset) => {}
            // (no more files can be opened right now, for example: it may be better in a moment)
            Err(e) => {
                eprintln!("ryvista: no connection can be taken: {e}");
                sleep(Duration::from_secs(1)).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// Those that stop in the middle of what they send, those that send a letter now and then, and those that do not read.
    #[tokio::test]
    async fn who_stops_in_the_middle_is_not_waited_for() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let to = listener.local_addr().unwrap();
        let long = axum::routing::get(|| async { vec![b'x'; 64 << 20] });
        let slow = axum::routing::get(|| async {
            sleep(Duration::from_secs(1)).await;
            "here"
        });
        let takes = axum::routing::post(|body: axum::body::Bytes| async move { body.len().to_string() });
        let router = Router::new()
            .route("/long", long)
            .route("/slow", slow)
            .route("/takes", takes);
        tokio::spawn(take(
            listener,
            router,
            std::future::pending(),
            3,
            Duration::from_millis(300),
        ));
        let began = Instant::now();
        let body = "POST /takes HTTP/1.1\r\nhost: a\r\ncontent-length: 1000\r\n\r\nx";
        let mut stuck = Vec::new();
        for text in [body, "GET /long HTTP/1.1\r\nhost: a\r\n\r\n"].repeat(3) {
            let mut c = TcpStream::connect(to).await.unwrap();
            c.write_all(text.as_bytes()).await.unwrap();
            stuck.push(c);
        }
        let mut drop = stuck.remove(0);
        tokio::spawn(async move {
            while drop.write_all(b"x").await.is_ok() {
                sleep(Duration::from_millis(100)).await;
            }
        });
        // (an answer that takes longer than that is waited for)
        for (ask, said) in [
            ("GET /slow HTTP/1.1\r\nhost: a\r\nconnection: close\r\n\r\n", "here"),
            (
                "POST /takes HTTP/1.1\r\nhost: a\r\nconnection: close\r\ncontent-length: 3\r\n\r\nabc",
                "3",
            ),
        ] {
            let mut c = TcpStream::connect(to).await.unwrap();
            c.write_all(ask.as_bytes()).await.unwrap();
            let mut answer = String::new();
            let read = c.read_to_string(&mut answer);
            timeout(Duration::from_secs(5), read).await.unwrap().unwrap();
            assert!(answer.ends_with(said), "{answer}");
        }
        assert!(began.elapsed() < Duration::from_secs(4), "{:?}", began.elapsed());
    }

    #[tokio::test]
    async fn silent_ones_do_not_keep_others_out() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let to = listener.local_addr().unwrap();
        let router = Router::new().route("/", axum::routing::get(|| async { "here" }));
        let stop = Arc::new(tokio::sync::Notify::new());
        let told = stop.clone();
        let task = tokio::spawn(async move {
            take(listener, router, told.notified(), 3, Duration::from_millis(300)).await;
        });
        let mut silent = Vec::new();
        for text in ["", "GET / HTTP/1.1\r\n", "GET", "", "GET /"] {
            let mut c = TcpStream::connect(to).await.unwrap();
            c.write_all(text.as_bytes()).await.unwrap();
            silent.push(c);
        }
        let mut c = TcpStream::connect(to).await.unwrap();
        let ask = b"GET / HTTP/1.1\r\nhost: a\r\nconnection: close\r\n\r\n";
        c.write_all(ask).await.unwrap();
        let mut answer = String::new();
        let read = c.read_to_string(&mut answer);
        timeout(Duration::from_secs(5), read).await.unwrap().unwrap();
        assert!(answer.ends_with("here"), "{answer}");
        stop.notify_one();
        timeout(Duration::from_secs(5), task).await.unwrap().unwrap();
        assert!((8..=MOST as usize).contains(&most()));
    }
}
