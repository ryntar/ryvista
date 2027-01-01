//! Ryvista in a window of its own: the same page from the same program inside, and a list of databases.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use std::{
    future::pending,
    path::{Path, PathBuf},
    sync::Arc,
};

use ryvista::own::Own;
use tauri::{
    App, Manager, Url, WebviewUrl, WebviewWindowBuilder,
    async_runtime::{block_on, spawn},
    webview::{DownloadEvent, PageLoadEvent},
};
use tauri_plugin_window_state::StateFlags;
use tokio::net::TcpListener;

const WINDOW: &str = "main";

fn main() {
    let state = tauri_plugin_window_state::Builder::new()
        .with_state_flags(StateFlags::SIZE | StateFlags::POSITION | StateFlags::MAXIMIZED | StateFlags::FULLSCREEN)
        .build();
    tauri::Builder::default()
        // (a second start shows the window that is there)
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(w) = app.get_webview_window(WINDOW) {
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
        }))
        .plugin(state)
        .setup(|app| open(app))
        .run(tauri::generate_context!())
        .expect("the window opens");
}

fn open(app: &App) -> Result<(), Box<dyn std::error::Error>> {
    let (settings, downloads) = folders(app)?;
    let own = Own::read(settings.join("desktop.json"))?;
    let (key, port) = (own.key.clone(), own.port());
    let listener = block_on(async {
        match TcpListener::bind(("127.0.0.1", port)).await {
            // (taken: any other one does, only saved views are not seen this time)
            Err(_) => TcpListener::bind(("127.0.0.1", 0)).await,
            ok => ok,
        }
    })?;
    let port = listener.local_addr()?.port();
    spawn(ryvista::serve(listener, Arc::new(ryvista::desktop(own)), pending()));

    let page: Url = format!("http://127.0.0.1:{port}/window/{key}").parse()?;
    #[cfg(feature = "check")]
    println!("at {page}");
    WebviewWindowBuilder::new(app, WINDOW, WebviewUrl::External(page))
        .title("Ryvista")
        .inner_size(1280.0, 860.0)
        .min_inner_size(400.0, 480.0)
        .zoom_hotkeys_enabled(true)
        // the window shows Ryvista and nothing else
        .on_navigation(move |to| to.host_str() == Some("127.0.0.1") && to.port() == Some(port))
        .on_document_title_changed(|window, title| {
            #[cfg(feature = "check")]
            println!("title: {title}");
            // (empty while a page is changed for another)
            if !title.is_empty() {
                let _ = window.set_title(&title);
            }
        })
        .on_download(move |_, event| {
            if let DownloadEvent::Requested { destination, .. } = event {
                let name = destination.file_name().map_or("documents".into(), PathBuf::from);
                *destination = free(&downloads, &name);
            }
            true
        })
        .on_page_load(|_window, load| {
            if load.event() == PageLoadEvent::Finished && load.url().path() == "/" {
                println!("Ryvista {}: the page is open", env!("CARGO_PKG_VERSION"));
                #[cfg(feature = "check")]
                {
                    let database = std::env::var("RYVISTA_CHECK_DATABASE").unwrap_or_default();
                    let script = include_str!("../check.js").replace("DATABASE", &database);
                    _window.eval(script).expect("the script runs");
                }
            }
        })
        .build()?;
    Ok(())
}

/// Where the list of databases is, and where files go.
fn folders(app: &App) -> tauri::Result<(PathBuf, PathBuf)> {
    #[cfg(feature = "check")]
    if let Some(folder) = std::env::var_os("RYVISTA_CHECK").map(PathBuf::from) {
        return Ok((folder.join("settings"), folder.join("downloads")));
    }
    Ok((app.path().app_config_dir()?, app.path().download_dir()?))
}

/// A name no file in the folder has yet: "logs.csv", "logs (2).csv".
fn free(folder: &Path, name: &Path) -> PathBuf {
    let part = |p: Option<&std::ffi::OsStr>| p.unwrap_or_default().to_string_lossy().into_owned();
    let (stem, end) = (part(name.file_stem()), part(name.extension()));
    let end = if end.is_empty() { end } else { format!(".{end}") };
    let names = std::iter::once(format!("{stem}{end}")).chain((2..).map(|n| format!("{stem} ({n}){end}")));
    names
        .map(|n| folder.join(n))
        .find(|p| !p.exists())
        .expect("some number is free")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_not_overwritten() {
        let folder = std::env::temp_dir().join(format!("ryvista-free-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        for name in ["logs.csv", "logs (2).csv", "logs (3).csv"] {
            let path = free(&folder, Path::new("logs.csv"));
            assert_eq!(path, folder.join(name));
            std::fs::write(path, "").unwrap();
        }
        std::fs::remove_dir_all(folder).unwrap();
    }
}
