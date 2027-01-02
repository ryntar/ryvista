//! Ryvista: a light view into Elasticsearch and Ryntar.
pub mod alerts;
mod computed;
pub mod config;
mod connections;
pub mod console;
pub mod db;
pub mod follow;
mod formula;
mod found;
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
pub mod updates;

use std::{future::Future, sync::Arc};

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
    let public = c.url.as_deref().and_then(|u| reqwest::Url::parse(u).ok());
    let host = public.as_ref().and_then(|u| u.host_str());
    // (an address of its own means that other people open it, through a proxy on this computer)
    let here = c.listen.ip().is_loopback();
    let local = here && host.is_none_or(|h| LOCAL.contains(&h));
    let of = |d| Db::new(d).map(|db| Arc::new(if local { db } else { db.for_others() }));
    let databases: Vec<_> = c.databases.iter().map(of).collect::<Result<_, _>>()?;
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
        port: public.as_ref().and_then(|u| u.port_or_known_default()),
        open: local || c.open_to_all,
        console: c.console,
        links: c.links.clone(),
        sessions: Default::default(),
        cookie: Default::default(),
        guesses: Default::default(),
        formulas: tokio::sync::Semaphore::new(2),
        alerts: Alerts::fixed(
            c.alerts.clone(),
            c.targets.clone(),
            c.url.clone(),
            c.state.as_ref().map(|p| p.with_extension("alerts")),
        )?,
        follows: {
            let home = |d: &config::Database| (d.name.clone(), follow::home(&d.url, d.ssh.as_deref()));
            let homes = c.databases.iter().map(home).collect();
            Follows::fixed(c.follows.clone(), c.state.clone(), homes)?
        },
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
        port: None,
        open: true,
        console: true,
        links: Vec::new(),
        sessions: Default::default(),
        cookie: Default::default(),
        guesses: Default::default(),
        formulas: tokio::sync::Semaphore::new(2),
        alerts,
        follows,
    };
    app.reopen(None);
    app
}

pub async fn serve(
    listener: tokio::net::TcpListener,
    app: Arc<App>,
    stop: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    app.served_at(listener.local_addr()?.port());
    let (watch, follow, kept) = (app.clone(), app.clone(), app.clone());
    tokio::select! {
        () = connections::run(listener, server::router(app), stop) => {}
        _ = alerts::run(watch) => unreachable!("alerts are checked for ever"),
        _ = follow::run(follow) => unreachable!("files are followed for ever"),
    }
    kept.close();
    // (and how far the files were read was written when they were followed no longer)
    if let Err(e) = kept.alerts.save() {
        eprintln!("ryvista: {e}");
    }
    Ok(())
}

/// Shows a text and nothing else, for a program that cannot start.
pub async fn say(listener: tokio::net::TcpListener, text: String) -> std::io::Result<()> {
    axum::serve(listener, axum::Router::new().fallback(async move || text)).await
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
