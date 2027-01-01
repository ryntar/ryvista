//! Ryvista: a light view into Elasticsearch and Ryntar.
pub mod config;
pub mod console;
pub mod db;
pub mod query;
pub mod server;

use std::{future::Future, sync::Arc, time::Duration};

use server::App;

pub fn app(c: &config::Config) -> Result<App, String> {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let databases = db::all(&c.databases)?;
    let local = c.listen.ip().is_loopback();
    let public = c.url.as_deref().and_then(|u| reqwest::Url::parse(u).ok());
    if !local && !c.open_to_all {
        // (a user of the config file, like a database without users, lets everyone in)
        if let Some(d) = databases.iter().find(|d| d.fixed.is_some()) {
            return Err(format!(
                "{}: everyone who reaches {} could read it as the user of the config file. \
                 If that is what you want, add --open-to-all",
                d.name, c.listen
            ));
        }
    }
    let hosts = local.then(|| {
        let mut hosts: Vec<String> = ["localhost", "127.0.0.1", "[::1]"].map(String::from).into();
        hosts.extend(public.as_ref().and_then(|u| u.host_str()).map(String::from));
        hosts
    });
    let secure = public.is_some_and(|u| u.scheme() == "https");
    Ok(App {
        databases,
        hosts,
        secure,
        open: local || c.open_to_all,
        console: c.console,
        links: c.links.clone(),
        sessions: Default::default(),
    })
}

pub async fn serve(
    listener: tokio::net::TcpListener,
    app: Arc<App>,
    stop: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    let stopping = Arc::new(tokio::sync::Notify::new());
    let told = stopping.clone();
    let graceful = axum::serve(listener, server::router(app)).with_graceful_shutdown(async move {
        stop.await;
        told.notify_one();
    });
    tokio::select! {
        r = graceful.into_future() => r,
        // (searches that are still running are not waited for any longer)
        _ = async { stopping.notified().await; tokio::time::sleep(Duration::from_secs(3)).await } => Ok(()),
    }
}
