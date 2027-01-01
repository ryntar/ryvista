//! Ryvista: a light view into Elasticsearch and Ryntar.
pub mod alerts;
mod computed;
pub mod config;
pub mod console;
pub mod db;
pub mod follow;
mod formula;
mod keep;
mod kql;
mod lines;
pub mod load;
pub mod manage;
pub mod own;
mod places;
mod post;
pub mod query;
pub mod send;
pub mod server;
pub mod ssh;

use std::{future::Future, sync::Arc, time::Duration};

use alerts::Alerts;
use db::Db;
use follow::Follows;
use own::Own;
use server::App;

/// A name nobody can guess.
fn random() -> String {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("the system gives random numbers");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn app(c: &config::Config) -> Result<App, String> {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let databases: Vec<_> = (c.databases.iter())
        .map(|d| Db::new(d).map(Arc::new))
        .collect::<Result<_, _>>()?;
    let public = c.url.as_deref().and_then(|u| reqwest::Url::parse(u).ok());
    let host = public.as_ref().and_then(|u| u.host_str());
    // (an address of its own means that other people open it, through a proxy on this computer)
    let here = c.listen.ip().is_loopback();
    let local = here && host.is_none_or(|h| LOCAL.contains(&h));
    if !local && !c.open_to_all {
        // (a user of the config file, like a database without users, lets everyone in)
        if let Some(d) = databases.iter().find(|d| d.fixed.is_some()) {
            return Err(format!(
                "{}: everyone who reaches {} could read it as the user of the config file. \
                 If that is what you want, add --open-to-all",
                d.name,
                c.url.clone().unwrap_or(c.listen.to_string())
            ));
        }
    }
    let hosts = (here || c.open_to_all).then(|| {
        let mut hosts: Vec<String> = LOCAL.map(String::from).into();
        hosts.extend(host.map(String::from));
        hosts
    });
    let secure = public.as_ref().is_some_and(|u| u.scheme() == "https");
    Ok(App {
        databases: databases.into(),
        own: None,
        local,
        hosts,
        secure,
        open: local || c.open_to_all,
        console: c.console,
        links: c.links.clone(),
        sessions: Default::default(),
        alerts: Alerts::fixed(c.alerts.clone(), c.targets.clone(), c.url.clone()),
        follows: Follows::fixed(c.follows.clone(), c.state.clone())?,
    })
}

const LOCAL: [&str; 3] = ["localhost", "127.0.0.1", "[::1]"];

/// For the window of the desktop program: one person, who keeps a list of databases.
pub fn desktop(own: Own, alerts: Alerts, follows: Follows) -> App {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let app = App {
        databases: Default::default(),
        own: Some(own),
        local: true,
        hosts: Some(LOCAL.map(String::from).into()),
        secure: false,
        open: true,
        console: true,
        links: Vec::new(),
        sessions: Default::default(),
        alerts,
        follows,
    };
    app.reopen();
    app
}

pub async fn serve(
    listener: tokio::net::TcpListener,
    app: Arc<App>,
    stop: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    let stopping = Arc::new(tokio::sync::Notify::new());
    let told = stopping.clone();
    let (watch, follow, kept) = (app.clone(), app.clone(), app.clone());
    let graceful = axum::serve(listener, server::router(app)).with_graceful_shutdown(async move {
        stop.await;
        told.notify_one();
    });
    let end = tokio::select! {
        r = graceful.into_future() => r,
        _ = alerts::run(watch) => unreachable!("alerts are checked for ever"),
        _ = follow::run(follow) => unreachable!("files are followed for ever"),
        // (searches that are still running are not waited for any longer)
        _ = async { stopping.notified().await; tokio::time::sleep(Duration::from_secs(3)).await } => Ok(()),
    };
    kept.close();
    if let Err(e) = kept.follows.save() {
        eprintln!("ryvista: {e}");
    }
    end
}

/// Opens an address in the browser of the system.
pub fn open(page: &str) {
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
