use std::{io::IsTerminal, process::ExitCode, sync::Arc};

use ryvista::{
    config::{self, Args, Config},
    serve,
};

fn main() -> ExitCode {
    let config = match config::parse(std::env::args().skip(1)) {
        Ok(Args::Run(c)) => c,
        Ok(Args::Print(text)) => {
            println!("{text}");
            return ExitCode::SUCCESS;
        }
        Err(e) => return fail(&e),
    };
    // (the work is passing bytes on: more threads would only hold more memory)
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get().min(4));
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(threads)
        .enable_all()
        .build();
    match runtime.map_err(|e| e.to_string()).and_then(|r| r.block_on(run(config))) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail(&e),
    }
}

fn fail(e: &str) -> ExitCode {
    eprintln!("ryvista: {e}");
    ExitCode::FAILURE
}

async fn run(config: Config) -> Result<(), String> {
    let (listen, browser) = (config.listen, config.browser);
    let app = Arc::new(ryvista::app(&config)?);
    let listener = tokio::net::TcpListener::bind(listen)
        .await
        .map_err(|e| format!("{listen}: {e}"))?;
    let address = listener.local_addr().map_err(|e| e.to_string())?;
    let page = config.url.unwrap_or(format!("http://{address}"));
    println!("Ryvista {} is at {page}", env!("CARGO_PKG_VERSION"));
    if browser && address.ip().is_loopback() && std::io::stdout().is_terminal() {
        open(&page);
    }
    serve(listener, app, stop()).await.map_err(|e| e.to_string())
}

fn open(page: &str) {
    let (program, args): (&str, &[&str]) = if cfg!(target_os = "macos") {
        ("open", &[])
    } else if cfg!(windows) {
        ("rundll32", &["url.dll,FileProtocolHandler"])
    } else {
        ("xdg-open", &[])
    };
    let quiet = std::process::Stdio::null;
    let _ = std::process::Command::new(program)
        .args(args)
        .arg(page)
        .stdout(quiet())
        .stderr(quiet())
        .spawn();
}

async fn stop() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = signal(SignalKind::terminate()).expect("a handler for the signal");
        tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = term.recv() => {} }
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;
}
