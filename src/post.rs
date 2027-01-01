//! What someone is told stays here until it arrived. What happens to one alert arrives in its order, and when more happened
//! before the first could be delivered, it is one message with the time of each.
use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
    time::Duration,
};

use jiff::{Timestamp, tz::TimeZone};

use crate::{
    alerts::{Notice, now},
    send,
    server::App,
};

/// Seconds until it is tried again. The last one counts for all that come after it.
const PAUSES: [u64; 5] = [5, 30, 120, 300, 600];
/// After so many times in vain it is said on the page.
const SAID: usize = 4;
/// What is older than this helps nobody.
const OLD: i64 = 86_400_000;
/// A message that is later than this says when it was.
const LATE: i64 = 30_000;
/// The most that is told at once: the first, and the last ones.
const NEWS: usize = 6;

struct Letter {
    id: u64,
    target: String,
    alert: String,
    news: Vec<Notice>,
    /// So many of them are on their way.
    sending: usize,
}

#[derive(Default)]
pub struct Letters(Mutex<(u64, Vec<Letter>)>);

impl Letters {
    /// The number of a new letter. None: there is one on its way already, and this goes with it.
    fn add(&self, target: &str, alert: &str, notice: Notice) -> Option<u64> {
        let mut all = self.0.lock().unwrap();
        if let Some(l) = all.1.iter_mut().find(|l| l.target == target && l.alert == alert) {
            l.news.push(notice);
            let second = l.sending.max(1);
            if l.news.len() > NEWS && second + 1 < l.news.len() {
                l.news.remove(second);
            }
            return None;
        }
        all.0 += 1;
        let id = all.0;
        all.1.push(Letter {
            id,
            target: target.into(),
            alert: alert.into(),
            news: vec![notice],
            sending: 0,
        });
        Some(id)
    }

    fn with<T>(&self, id: u64, f: impl FnOnce(&mut Letter) -> T) -> Option<T> {
        self.0.lock().unwrap().1.iter_mut().find(|l| l.id == id).map(f)
    }

    fn drop(&self, id: u64) {
        self.0.lock().unwrap().1.retain(|l| l.id != id);
    }

    /// What was on its way has arrived. True when there is nothing more to tell.
    fn arrived(&self, id: u64) -> bool {
        let mut all = self.0.lock().unwrap();
        let Some(at) = all.1.iter().position(|l| l.id == id) else {
            return true;
        };
        let l = &mut all.1[at];
        l.news.drain(..l.sending);
        l.sending = 0;
        let none = l.news.is_empty();
        if none {
            all.1.remove(at);
        }
        none
    }

    /// The alerts that have something to tell which has not arrived.
    pub fn waiting(&self) -> HashSet<String> {
        self.0.lock().unwrap().1.iter().map(|l| l.alert.clone()).collect()
    }

    pub fn target_renamed(&self, old: &str, new: &str) {
        for l in self.0.lock().unwrap().1.iter_mut().filter(|l| l.target == old) {
            l.target = new.into();
        }
    }

    pub fn alert_renamed(&self, old: &str, new: &str) {
        for l in self.0.lock().unwrap().1.iter_mut().filter(|l| l.alert == old) {
            l.alert = new.into();
        }
    }

    /// The alert is gone, and so is what it had to say.
    pub fn alert_removed(&self, name: &str) {
        self.0.lock().unwrap().1.retain(|l| l.alert != name);
    }
}

fn clock(at: i64) -> String {
    let t = Timestamp::from_millisecond(at).unwrap_or_default();
    let t = t.to_zoned_datetime(TimeZone::system());
    t.strftime("%Y-%m-%d %H:%M:%S %:z").to_string()
}

/// All that happened as one message. The newest says what it is called.
fn together(news: &[Notice], now: i64) -> Option<Notice> {
    let mut out = news.last()?.clone();
    if news.len() > 1 {
        let line = |n: &Notice| format!("{}: {}", clock(n.at), n.text);
        out.text = news.iter().map(line).collect::<Vec<_>>().join("\n");
    } else if now - out.at > LATE {
        out.text = format!("{}: {}", clock(out.at), out.text);
    }
    Some(out)
}

/// Sends this, sooner or later.
pub fn tell(app: &Arc<App>, target: &str, alert: &str, notice: &Notice) {
    if let Some(id) = app.alerts.letters.add(target, alert, notice.clone()) {
        tokio::spawn(deliver(app.clone(), id));
    }
}

async fn deliver(app: Arc<App>, id: u64) {
    let letters = &app.alerts.letters;
    let mut tries = 0;
    loop {
        let next = letters.with(id, |l| {
            l.sending = l.news.len();
            (l.target.clone(), l.alert.clone(), together(&l.news, now()))
        });
        let Some((target, alert, Some(notice))) = next else {
            return;
        };
        // (as it is now: someone may have corrected it in the meantime)
        let Some(to) = app.alerts.target(&target) else {
            return letters.drop(id);
        };
        match send::send(&to, &notice).await {
            Ok(()) => {
                if tries >= SAID {
                    app.alerts.note(&alert, format!("{target} was told at last"));
                }
                let all = letters.arrived(id);
                app.alerts.new_to_keep();
                if all {
                    return;
                }
                tries = 0;
            }
            Err(e) => {
                letters.with(id, |l| l.sending = 0);
                tries += 1;
                if now() - notice.at > OLD {
                    app.alerts.note(&alert, format!("{target} was not told: {e}"));
                    return letters.drop(id);
                }
                if tries == SAID {
                    let text = format!("{target} was not told so far, it is tried again and again: {e}");
                    app.alerts.note(&alert, text);
                }
                let pause = PAUSES[(tries - 1).min(PAUSES.len() - 1)];
                tokio::time::sleep(Duration::from_secs(pause)).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn news(text: &str, at: i64) -> Notice {
        Notice {
            at,
            ..Notice::new(format!("title {text}"), text.into())
        }
    }

    #[test]
    fn what_happened_stays_in_its_order() {
        let all = Letters::default();
        let id = all.add("bot", "a", news("rings", 0)).unwrap();
        assert!(all.add("bot", "b", news("x", 0)).is_some() && all.add("web", "a", news("x", 0)).is_some());
        let send = |now| {
            all.with(id, |l| {
                l.sending = l.news.len();
                together(&l.news, now).unwrap()
            })
        };
        assert_eq!(send(0).unwrap().text, "rings");
        // it comes to an end while the first is on its way
        assert!(all.add("bot", "a", news("is over", 60_000)).is_none());
        assert!(!all.arrived(id));
        assert_eq!(send(60_000).unwrap().text, "is over");
        assert!(all.arrived(id) && send(0).is_none());

        // and here the first did not arrive: one message with both
        let id = all.add("bot", "a", news("rings", 0)).unwrap();
        for i in 1..20 {
            all.add("bot", "a", news(&i.to_string(), i * 1000));
        }
        all.target_renamed("bot", "robot");
        let (target, told) = all
            .with(id, |l| (l.target.clone(), together(&l.news, 0).unwrap()))
            .unwrap();
        let lines: Vec<&str> = told.text.lines().map(|l| l.rsplit(' ').next().unwrap()).collect();
        assert_eq!((target.as_str(), told.title.as_str()), ("robot", "title 19"));
        assert_eq!(lines, ["rings", "15", "16", "17", "18", "19"]);
        all.alert_removed("a");
        assert!(all.with(id, |_| ()).is_none());
    }

    #[test]
    fn what_is_late_says_when_it_was() {
        assert_eq!(together(&[news("x", 0)], 1000).unwrap().text, "x");
        assert!(together(&[news("x", 0)], 60_000).unwrap().text.starts_with("19"));
    }
}
