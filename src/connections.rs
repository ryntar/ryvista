//! The connections of browsers. One that says nothing is closed, and there are never more than this program has room for: else
//! a few silent ones would keep everyone else out.
use std::{io, sync::Arc, time::Duration};

use axum::Router;
use hyper::server::conn::http1;
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    server::graceful::GracefulShutdown,
    service::TowerToHyperService,
};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::Semaphore,
    time::{sleep, timeout},
};

/// So long a browser may take to say what it wants, also after the answer before.
const SILENT: Duration = Duration::from_secs(20);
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

pub async fn run(listener: TcpListener, router: Router, stop: impl Future<Output = ()>) {
    take(listener, router, stop, most(), SILENT).await;
}

async fn take(listener: TcpListener, router: Router, stop: impl Future<Output = ()>, most: usize, silent: Duration) {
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
