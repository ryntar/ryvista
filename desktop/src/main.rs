//! Ryvista in a window of its own: the same page from the same program inside, and a list of databases.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod updates;

use std::{future::pending, path::PathBuf, sync::Arc};

use ryvista::{alerts::Alerts, follow::Follows, own::Own, server};
use tauri::{
    App, AppHandle, Manager, Url, UserAttentionType, WebviewUrl, WebviewWindowBuilder, WindowEvent,
    async_runtime::{block_on, spawn},
    webview::{NewWindowResponse, PageLoadEvent},
};
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_window_state::{AppHandleExt, StateFlags};
use tokio::net::TcpListener;

const WINDOW: &str = "main";
const KEPT: StateFlags = (StateFlags::SIZE.union(StateFlags::POSITION))
    .union(StateFlags::MAXIMIZED)
    .union(StateFlags::FULLSCREEN);

fn main() {
    #[cfg(target_os = "linux")]
    updates::certificates();
    let state = tauri_plugin_window_state::Builder::new().with_state_flags(KEPT).build();
    tauri::Builder::default()
        // (a second start shows the window that is there)
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            show(app);
        }))
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(state)
        .on_window_event(|window, event| {
            // as other programs of a Mac do: the window goes, the program stays and watches, and its icon brings it back
            if let WindowEvent::CloseRequested { api, .. } = event
                && cfg!(target_os = "macos")
                && let Some(app) = window.try_state::<Arc<server::App>>()
                && (app.alerts.watching() || app.follows.running())
            {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .setup(|app| open(app).or_else(|e| explain(app, e.to_string())))
        .build(tauri::generate_context!())
        .expect("the window opens")
        .run(|app, event| match event {
            tauri::RunEvent::Exit => {
                end(app);
                updates::at_exit(app);
            }
            #[cfg(target_os = "macos")]
            tauri::RunEvent::Reopen { .. } => show(app),
            _ => {}
        });
}

/// What has to be done before the program is gone.
fn end(app: &AppHandle) {
    let _ = app.save_window_state(KEPT);
    if let Some(app) = app.try_state::<Arc<server::App>>() {
        app.close();
    }
}

fn show(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(WINDOW) {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

fn open(app: &App) -> Result<(), Box<dyn std::error::Error>> {
    let (settings, downloads) = folders(app)?;
    let own = Own::read(settings.join("desktop.json"), downloads)?;
    let mut alerts = Alerts::read(settings.join("alerts.json"))?;
    let handle = app.handle().clone();
    alerts.tell = Some(Box::new(move |notice| {
        #[cfg(feature = "check")]
        println!("told: {}: {}", notice.title, notice.text);
        // (a system may not show messages of programs, or be told to keep quiet: the icon of the program moves too)
        let shown = handle
            .notification()
            .builder()
            .title(&notice.title)
            .body(&notice.text)
            .show();
        if let Err(e) = shown {
            eprintln!("The system did not show a message: {e}");
        }
        if let Some(w) = handle.get_webview_window(WINDOW) {
            let _ = w.request_user_attention(Some(UserAttentionType::Informational));
        }
    }));
    let follows = Follows::read(settings.join("follow.json"), settings.join("follow-places.json"))?;
    let (key, port) = (own.key.clone(), own.port());
    let listener = block_on(async {
        match TcpListener::bind(("127.0.0.1", port)).await {
            // (taken: any other one does)
            Err(_) => TcpListener::bind(("127.0.0.1", 0)).await,
            ok => ok,
        }
    })?;
    let port = listener.local_addr()?.port();
    let ryvista = Arc::new(ryvista::desktop(own, alerts, follows));
    app.manage(ryvista.clone());
    spawn(ryvista::serve(listener, ryvista, pending()));
    spawn(updates::watch(app.handle().clone()));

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
            {
                println!("title: {title}");
                if title == "check close" {
                    let _ = window.close();
                }
                if title == "check quit" {
                    window.app_handle().exit(0);
                }
            }
            // (empty while a page is changed for another)
            if !title.is_empty() {
                let _ = window.set_title(&title);
            }
        })
        // (files are dropped on the page, which reads them itself)
        .disable_drag_drop_handler()
        // links that lead elsewhere open in the browser
        .on_new_window(|to, _| {
            if matches!(to.scheme(), "http" | "https") {
                ryvista::open(to.as_str());
            }
            NewWindowResponse::Deny
        })
        // (the page gives its files to the program, see own.rs: each system does downloads in its own way)
        .on_download(|_, _| false)
        .on_page_load(|window, load| {
            if load.event() == PageLoadEvent::Finished && load.url().path() == "/" {
                println!("Ryvista {}: the page is open", window.package_info().version);
                #[cfg(feature = "check")]
                {
                    let database = std::env::var("RYVISTA_CHECK_DATABASE").unwrap_or_default();
                    let log = std::env::var("RYVISTA_CHECK_LOG").unwrap_or_default();
                    let script = include_str!("../check.js").replace("DATABASE", &database);
                    // (with the marks around it, and two \\ for each \\ of Windows)
                    let mut script = script.replace("'LOGFILE'", &format!("{log:?}"));
                    if let Ok(what) = std::env::var("RYVISTA_CHECK_WHAT") {
                        script = include_str!("../check-updates.js").replace("WHAT", &what);
                    }
                    window.eval(script).expect("the script runs");
                }
            }
        })
        .build()?;
    Ok(())
}

/// A window that says why there is no Ryvista in it: without a word the program would only not appear.
fn explain(app: &App, why: String) -> Result<(), Box<dyn std::error::Error>> {
    eprintln!("ryvista: {why}");
    let listener = block_on(TcpListener::bind(("127.0.0.1", 0)))?;
    let page: Url = format!("http://{}", listener.local_addr()?).parse()?;
    spawn(ryvista::say(listener, format!("Ryvista cannot start.\n\n{why}")));
    WebviewWindowBuilder::new(app, WINDOW, WebviewUrl::External(page))
        .title("Ryvista cannot start")
        .inner_size(640.0, 240.0)
        .on_page_load(|_, load| {
            #[cfg(feature = "check")]
            if load.event() == PageLoadEvent::Finished {
                println!("explained");
            }
            let _ = load;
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
    let p = app.path();
    // (a Linux without a desktop around it may have no such folder)
    Ok((p.app_config_dir()?, p.download_dir().or_else(|_| p.home_dir())?))
}
