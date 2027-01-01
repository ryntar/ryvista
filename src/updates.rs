//! New versions of the desktop program: what the window knows of them. It looks for them, loads and installs them itself, see
//! desktop/src/updates.rs.
use std::sync::{Mutex, OnceLock};

use serde::Serialize;
use tokio::sync::Notify;

#[derive(Serialize, Clone, Default, PartialEq, Debug)]
pub struct Now {
    /// The version that is here and only needs a new start.
    pub ready: Option<String>,
    /// Why there is none, when that is not for want of a new version.
    pub note: Option<String>,
}

/// Puts the new version in the place of this one and starts it. It comes back only when that did not work.
type Restart = Box<dyn Fn() -> Result<(), String> + Send + Sync>;

#[derive(Default)]
pub struct Updates {
    now: Mutex<Now>,
    switched: Notify,
    restart: OnceLock<Restart>,
}

impl Updates {
    pub fn now(&self) -> Now {
        self.now.lock().unwrap().clone()
    }

    pub fn set(&self, now: Now) {
        *self.now.lock().unwrap() = now;
    }

    /// Waits until someone has switched them on or off.
    pub async fn switched(&self) {
        self.switched.notified().await;
    }

    pub(crate) fn switch(&self) {
        self.switched.notify_one();
    }

    pub fn restart_with(&self, f: impl Fn() -> Result<(), String> + Send + Sync + 'static) {
        let _ = self.restart.set(Box::new(f));
    }

    /// (it may ask for a password, and waits for it)
    pub(crate) fn restart(&self) -> Result<(), String> {
        let none = || "There is no new version here".to_string();
        if self.now().ready.is_none() {
            return Err(none());
        }
        self.restart.get().ok_or_else(none)?()
    }
}
