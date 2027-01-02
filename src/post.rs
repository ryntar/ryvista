//! What someone is told stays here until it arrived. What happens to one alert arrives in its order, and when more happened
//! before the first could be delivered, it is one message with the time of each.
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use jiff::{Timestamp, tz::TimeZone};
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;

use crate::{
    alerts::{Notice, now},
    lines::number,
    send::{self, Target},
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

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Letter {
    #[serde(skip)]
    id: u64,
    target: String,
    /// The mailbox it goes to, and all that the target had then: who has corrected one in the meantime means the same people.
    #[serde(default, rename = "box", skip_serializing_if = "String::is_empty")]
    to: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    among: Vec<String>,
    #[serde(skip)]
    alert: String,
    news: Vec<Notice>,
    /// So many of them are on their way.
    #[serde(skip)]
    sending: usize,
}

impl Letter {
    /// Who is told, in words.
    fn who(&self) -> String {
        match self.to.as_str() {
            "" => self.target.clone(),
            to => format!("{} ({to})", self.target),
        }
    }

    /// Where it goes now. False: to nobody.
    fn goes_to(&mut self, now: Vec<String>) -> bool {
        if !now.contains(&self.to) {
            let gone = self.among.iter().filter(|b| !now.contains(b));
            let mut new = now.iter().filter(|b| !self.among.contains(b));
            let to = gone.into_iter().position(|b| *b == self.to).and_then(|n| new.nth(n));
            let Some(to) = to.cloned() else { return false };
            self.to = to;
        }
        self.among = now;
        true
    }
}

#[derive(Default)]
pub struct Letters {
    /// The last number, and all of them.
    all: Mutex<(u64, Vec<Letter>)>,
    /// Someone has changed where they go.
    changed: Notify,
}

impl Letters {
    /// What is new for an alert: one letter for each box. Gives the numbers of new letters. Where one is on its way already,
    /// this goes with it.
    pub fn tell(&self, target: &Target, alert: &str, notice: &Notice) -> Vec<u64> {
        let all = target.boxes();
        let add = |to: &String| self.add(&target.name, to, &all, alert, notice.clone());
        all.iter().filter_map(add).collect()
    }

    fn add(&self, target: &str, to: &str, among: &[String], alert: &str, notice: Notice) -> Option<u64> {
        let mut all = self.all.lock().unwrap();
        let same = |l: &&mut Letter| l.target == target && l.to == to && l.alert == alert;
        if let Some(l) = all.1.iter_mut().find(same) {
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
            to: to.into(),
            among: among.to_vec(),
            alert: alert.into(),
            news: vec![notice],
            sending: 0,
        });
        Some(id)
    }

    fn with<T>(&self, id: u64, f: impl FnOnce(&mut Letter) -> T) -> Option<T> {
        self.all.lock().unwrap().1.iter_mut().find(|l| l.id == id).map(f)
    }

    fn drop(&self, id: u64) {
        self.all.lock().unwrap().1.retain(|l| l.id != id);
    }

    /// What was on its way has arrived. True when there is nothing more to tell.
    fn arrived(&self, id: u64) -> bool {
        let mut all = self.all.lock().unwrap();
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

    /// What an alert has to tell and has not arrived, to be written down.
    pub fn of(&self, alert: &str) -> Vec<Letter> {
        let all = self.all.lock().unwrap();
        all.1.iter().filter(|l| l.alert == alert).cloned().collect()
    }

    /// Those that were written down before the program ended.
    pub fn restore(&self, alert: &str, letters: Vec<Letter>) {
        let mut all = self.all.lock().unwrap();
        for l in letters.into_iter().filter(|l| !l.news.is_empty()) {
            all.0 += 1;
            let (id, alert) = (all.0, alert.into());
            all.1.push(Letter { id, alert, ..l });
        }
    }

    fn numbers(&self) -> Vec<u64> {
        self.all.lock().unwrap().1.iter().map(|l| l.id).collect()
    }

    /// Someone may have corrected what kept them from arriving.
    pub fn again(&self) {
        self.changed.notify_waiters();
    }

    pub fn target_removed(&self, name: &str) {
        self.all.lock().unwrap().1.retain(|l| l.target != name);
    }

    pub fn target_renamed(&self, old: &str, new: &str) {
        for l in self.all.lock().unwrap().1.iter_mut().filter(|l| l.target == old) {
            l.target = new.into();
        }
    }

    pub fn alert_renamed(&self, old: &str, new: &str) {
        for l in self.all.lock().unwrap().1.iter_mut().filter(|l| l.alert == old) {
            l.alert = new.into();
        }
    }

    /// The alert is gone, and so is what it had to say.
    pub fn alert_removed(&self, name: &str) {
        self.all.lock().unwrap().1.retain(|l| l.alert != name);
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

/// The same for each time these are sent, whenever that is: who gets them twice can know it.
fn id(news: &[Notice]) -> String {
    let all: String = (news.iter())
        .map(|n| format!("{}\n{}\n{}\n", n.at, n.title, n.text))
        .collect();
    format!("{:016x}", number(all.as_bytes()))
}

/// Sends these, sooner or later.
pub fn send_all(app: &Arc<App>, letters: Vec<u64>) {
    for id in letters {
        tokio::spawn(deliver(app.clone(), id));
    }
}

/// Goes on with what had not arrived when the program ended.
pub fn go_on(app: &Arc<App>) {
    send_all(app, app.alerts.letters.numbers());
}

async fn deliver(app: Arc<App>, id: u64) {
    let letters = &app.alerts.letters;
    let (mut tries, mut unsure) = (0, 0);
    loop {
        let Some((target, alert)) = letters.with(id, |l| (l.target.clone(), l.alert.clone())) else {
            return;
        };
        // (as it is now: someone may have corrected it in the meantime)
        let target = app.alerts.target_of(&alert, &target);
        let next = target.and_then(|target| {
            letters.with(id, |l| {
                l.sending = l.news.len();
                let goes = l.goes_to(target.boxes());
                let notice = together(&l.news, now()).filter(|_| goes);
                notice.map(|notice| (target, l.to.clone(), l.who(), notice, self::id(&l.news)))
            })?
        });
        let Some((target, to, who, notice, key)) = next else {
            letters.drop(id);
            return app.alerts.new_to_keep();
        };
        let changed = letters.changed.notified();
        let sent = send::send(&target, &to, &notice, &key).await;
        unsure += u32::from(sent.as_ref().is_err_and(|e| e.unsure));
        match sent {
            // (it has the message, and never says so: nobody wants the same one all day)
            Err(e) if e.unsure && unsure >= 2 => {
                let text = format!("{who} got a message twice and did not say that it has it: {}", e.text);
                app.alerts.note(&alert, text);
                if letters.arrived(id) {
                    return;
                }
                (tries, unsure) = (0, 0);
            }
            Ok(()) => {
                if tries >= SAID {
                    app.alerts.note(&alert, format!("{who} was told at last"));
                }
                let all = letters.arrived(id);
                app.alerts.new_to_keep();
                if all {
                    return;
                }
                (tries, unsure) = (0, 0);
            }
            Err(send::Failed { text: e, .. }) => {
                letters.with(id, |l| l.sending = 0);
                tries += 1;
                if now() - notice.at > OLD {
                    letters.drop(id);
                    return app.alerts.note(&alert, format!("{who} was not told: {e}"));
                }
                if tries == SAID {
                    let text = format!("{who} was not told so far, it is tried again and again: {e}");
                    app.alerts.note(&alert, text);
                }
                let pause = PAUSES[(tries - 1).min(PAUSES.len() - 1)];
                let pause = tokio::time::sleep(Duration::from_secs(pause));
                tokio::select! { () = pause => {}, () = changed => {} }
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
        let add = |target: &str, alert: &str, n: Notice| all.add(target, "", &[String::new()], alert, n);
        let id = add("bot", "a", news("rings", 0)).unwrap();
        assert!(add("bot", "b", news("x", 0)).is_some() && add("web", "a", news("x", 0)).is_some());
        let send = |now| {
            all.with(id, |l| {
                l.sending = l.news.len();
                together(&l.news, now).unwrap()
            })
        };
        assert_eq!(send(0).unwrap().text, "rings");
        // it comes to an end while the first is on its way
        assert!(add("bot", "a", news("is over", 60_000)).is_none());
        assert!(!all.arrived(id));
        assert_eq!(send(60_000).unwrap().text, "is over");
        assert!(all.arrived(id) && send(0).is_none());

        // and here the first did not arrive: one message with both
        let id = add("bot", "a", news("rings", 0)).unwrap();
        for i in 1..20 {
            add("bot", "a", news(&i.to_string(), i * 1000));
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

    /// Who has the message gets it only once, and who corrects a mailbox has the letter sent there.
    #[test]
    fn each_mailbox_has_its_own() {
        let mail = |to: &str| -> Target {
            let mail = serde_json::json!({"name": "m", "kind": "mail", "server": "h", "port": 1, "security": "none",
                "from": "a@b.c", "to": to});
            serde_json::from_value(mail).unwrap()
        };
        let all = Letters::default();
        let (ann, ben) = ("ann@b.c", "ben@b.c");
        let ids = all.tell(&mail("ann@b.c, ben@b.c"), "a", &news("rings", 0));
        all.with(ids[0], |l| l.sending = 1);
        assert!(all.arrived(ids[0]));
        // (written down and read again)
        let text = serde_json::to_string(&all.of("a")).unwrap();
        let all = Letters::default();
        all.restore("a", serde_json::from_str(&text).unwrap());
        assert_eq!(all.numbers().len(), 1);
        let ids = all.tell(&mail("ann@b.c, ben@b.c"), "a", &news("is over", 1));
        assert_eq!(ids.len(), 1);
        let has = |to: &str| all.of("a").iter().find(|l| l.to == to).unwrap().news.len();
        assert_eq!((has(ann), has(ben)), (1, 2));
        for (now, to) in [
            (vec![ann, "ben@x.y"], Some("ben@x.y")),
            (vec!["new@x.y", ann, ben], Some(ben)),
            (vec![ann], None),
        ] {
            let mut l = all.of("a").into_iter().find(|l| l.to == ben).unwrap();
            let goes = l.goes_to(now.into_iter().map(String::from).collect());
            assert_eq!(goes.then_some(l.to.as_str()), to);
        }
    }

    /// Someone else may get the name of a target, and nothing that was for the first one.
    #[test]
    fn nothing_waits_for_a_target_that_is_gone() {
        let all = Letters::default();
        all.add("w", "", &[String::new()], "a", news("rings", 0));
        all.add("x", "", &[String::new()], "a", news("rings", 0));
        all.target_removed("w");
        assert_eq!(all.of("a").iter().map(|l| l.target.as_str()).collect::<Vec<_>>(), ["x"]);
    }

    #[test]
    fn the_same_message_is_known_again() {
        let (a, b) = (news("rings", 0), news("is over", 1));
        assert_eq!(id(std::slice::from_ref(&a)), id(std::slice::from_ref(&a)));
        assert_ne!(id(std::slice::from_ref(&a)), id(&[a, b]));
    }

    #[test]
    fn what_is_late_says_when_it_was() {
        assert_eq!(together(&[news("x", 0)], 1000).unwrap().text, "x");
        assert!(together(&[news("x", 0)], 60_000).unwrap().text.starts_with("19"));
    }
}
