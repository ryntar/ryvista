//! New versions: looked for where the releases are, loaded while the program is at work, and only taken with our signature.
//! "Restart to update" in the window puts them in place. What someone never presses is put in place when they quit, on a Mac.
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use ryvista::{server::App, updates::Now};
use tauri::{
    AppHandle, Manager,
    utils::{config::BundleType, platform},
};
use tauri_plugin_updater::{Update, UpdaterExt};
use tokio::time::sleep;

/// After the start, so that the window comes first; then four times a day, and sooner after a failure.
const FIRST: Duration = Duration::from_secs(if cfg!(feature = "check") { 1 } else { 10 });
const AGAIN: Duration = Duration::from_secs(6 * 3600);
const FAILED: Duration = Duration::from_secs(3600);

/// A new version that is loaded and not in place yet.
#[derive(Default)]
struct Loaded(Mutex<Option<(Update, Vec<u8>)>>);

/// How this program came onto the computer, which is how the new one comes too.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    /// It can be changed for the new one at any time without a question: the running one keeps its own file.
    Free,
    /// Someone has to be there: it asks for a password, or ends the program.
    Asks,
    /// (a Mac takes messages only from a program that is as it was signed, so the new one comes when this one ends)
    AtTheEnd,
}

/// The updater takes the folder around a program on a Mac for the whole of it, and a file without a package for an AppImage.
/// So it is asked only where it is right.
fn place() -> Result<Place, String> {
    let by_hand = || "This Ryvista was built by hand, so it does not change itself for a new version.".to_string();
    let exe = platform::current_exe().map_err(|e| e.to_string())?;
    match platform::bundle_type() {
        #[cfg(target_os = "macos")]
        Some(BundleType::App) => {
            use rustix::{fs, io::Errno};
            let app = exe
                .ancestors()
                .nth(3)
                .filter(|a| exe.starts_with(a.join("Contents/MacOS")));
            let app = app
                .filter(|a| a.extension() == Some("app".as_ref()))
                .ok_or_else(by_hand)?;
            let may = |p| fs::access(p, fs::Access::WRITE_OK);
            let around = app.parent().ok_or_else(by_hand)?;
            match may(around).and_then(|()| may(app)) {
                Ok(()) => {
                    // (the updater moves folders between here and the one for temporary files, which goes on one disk only)
                    use std::os::macos::fs::MetadataExt;
                    let disk = |p: &std::path::Path| p.metadata().map(|m| m.st_dev()).ok();
                    if disk(around) != disk(&tempfile::env::temp_dir()) {
                        let _ = tempfile::env::override_temp_dir(around);
                    }
                    Ok(Place::AtTheEnd)
                }
                // (started from the disk image, or from Downloads, which a Mac shows to it as a folder nobody can write to)
                Err(Errno::ROFS) => {
                    Err("Move Ryvista into the folder Applications: where it is now it cannot get new versions.".into())
                }
                Err(_) => Ok(Place::Asks),
            }
        }
        Some(BundleType::AppImage) if std::env::var_os("APPIMAGE").is_some() => Ok(Place::Free),
        Some(BundleType::Deb | BundleType::Nsis) => Ok(Place::Asks),
        _ => {
            let _ = exe;
            Err(by_hand())
        }
    }
}

/// Looks for new versions as long as the program runs.
pub async fn watch(app: AppHandle) {
    let ryvista = app.state::<Arc<App>>().inner().clone();
    let Some(own) = &ryvista.own else { return };
    let signed = app.config().plugins.0.get("updater").is_some_and(|u| u["pubkey"] != "");
    let place = match place() {
        Ok(p) if signed || cfg!(feature = "check") => p,
        other => {
            let note = other
                .err()
                .unwrap_or("This Ryvista was built without a place to get new versions from.".into());
            return own.updates.set(Now {
                ready: None,
                note: Some(note),
            });
        }
    };
    app.manage(Loaded::default());
    let loaded = app.state::<Loaded>();
    let handle = app.clone();
    own.updates.restart_with(move || restart(&handle));
    sleep(FIRST).await;
    loop {
        let mut pause = AGAIN;
        if own.wants_updates() {
            let ready = own.updates.now().ready;
            let found = async {
                let Some(new) = look(&app).await?.filter(|u| ready.as_ref() != Some(&u.version)) else {
                    return Ok(None);
                };
                let bytes = new.download(|_, _| {}, || {}).await?;
                let version = new.version.clone();
                // (switched off while it was loaded)
                if !own.wants_updates() {
                    return Ok(None);
                }
                if place == Place::Free {
                    let put = tauri::async_runtime::spawn_blocking(move || new.install(bytes));
                    put.await.map_err(tauri_plugin_updater::Error::from)??;
                } else {
                    *loaded.0.lock().unwrap() = Some((new, bytes));
                }
                Ok::<_, tauri_plugin_updater::Error>(Some(version))
            };
            match found.await {
                Ok(new) => own.updates.set(Now {
                    ready: new.or(ready),
                    note: None,
                }),
                Err(e) => {
                    pause = FAILED;
                    eprintln!("ryvista: no look at new versions: {e}");
                    own.updates.set(Now {
                        ready,
                        note: Some(format!("The last look for a new version failed: {e}")),
                    });
                }
            }
        } else if loaded.0.lock().unwrap().take().is_some() {
            own.updates.set(Now::default());
        }
        if let Some(w) = app.get_webview_window(super::WINDOW) {
            let _ = w.eval("dispatchEvent(new Event('ryvista-updates'))");
        }
        tokio::select! {
            () = sleep(pause) => {}
            () = own.updates.switched() => {}
        }
    }
}

async fn look(app: &AppHandle) -> tauri_plugin_updater::Result<Option<Update>> {
    let handle = app.clone();
    let builder = app
        .updater_builder()
        .configure_client(|c| {
            c.connect_timeout(Duration::from_secs(20))
                .read_timeout(Duration::from_secs(60))
        })
        // (the installer of Windows ends this program without a word to it)
        .on_before_exit(move || super::end(&handle));
    #[cfg(feature = "check")]
    let builder = {
        let of = |name| std::env::var(name).unwrap_or_default();
        let Ok(from) = of("RYVISTA_CHECK_UPDATES").parse() else {
            return Ok(None);
        };
        builder.endpoints(vec![from])?.pubkey(of("RYVISTA_CHECK_KEY"))
    };
    builder.build()?.check().await
}

fn restart(app: &AppHandle) -> Result<(), String> {
    // (held while it is put in place: a second press waits, and finds it done)
    let loaded = app.state::<Loaded>();
    let mut loaded = loaded.0.lock().unwrap();
    if let Some((new, bytes)) = loaded.as_ref() {
        new.install(bytes)
            .map_err(|e| format!("The new version could not be put in place: {e}"))?;
    }
    *loaded = None;
    app.request_restart();
    Ok(())
}

/// The program ends. What is loaded takes its place, when that needs nobody's answer.
pub fn at_exit(app: &AppHandle) {
    let Some(loaded) = app.try_state::<Loaded>() else {
        return;
    };
    if let Ok(mut loaded) = loaded.0.try_lock()
        && let Some((new, bytes)) = loaded.take()
        && place() == Ok(Place::AtTheEnd)
        && let Err(e) = new.install(bytes)
    {
        eprintln!("ryvista: the new version could not be put in place: {e}");
    }
}

/// The updater tells programs of Linux to take the certificates of Debian, where others have none, and the databases would no
/// longer be believed either. So they are told where they really are, before anything else runs.
#[cfg(target_os = "linux")]
pub fn certificates() {
    const PLACES: [&str; 5] = [
        "/etc/ssl/certs/ca-certificates.crt",
        "/etc/pki/tls/certs/ca-bundle.crt",
        "/etc/pki/ca-trust/extracted/pem/tls-ca-bundle.pem",
        "/etc/ssl/ca-bundle.pem",
        "/etc/ssl/cert.pem",
    ];
    if std::env::var_os("SSL_CERT_FILE").is_none()
        && let Some(file) = PLACES.iter().find(|p| std::path::Path::new(p).is_file())
    {
        // SAFETY: the program has only this thread yet
        unsafe { std::env::set_var("SSL_CERT_FILE", file) };
    }
}
