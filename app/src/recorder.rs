//! Writes the time machine's history from its own thread. It only ever runs when Orbit has been
//! told that a window moved, opened or came to the front.
use crate::shell::InstalledApp;
use crate::util::*;
use crate::wm;
use orbit_core::history::{self, Snapshot};
use orbit_core::model::AppRef;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;

pub enum Ask {
    Snap(Arc<Vec<InstalledApp>>),
    Load,
    Go(u64),
    Forget,
}

pub enum Got {
    All(Vec<Snapshot>),
    /// Apps in the history, the most used first.
    Apps(Vec<AppRef>),
    Moment(u64, Option<Snapshot>),
    /// The layout from before the PC restarted.
    Restart(Snapshot),
    Forgotten,
    Failed(String),
}

pub fn start(dir: PathBuf, reply: impl Fn(Got) + Send + 'static) -> Sender<Ask> {
    let (tx, rx) = channel();
    std::thread::Builder::new()
        .name("history".into())
        .spawn(move || {
            com_init();
            history::prune(&dir, history::day_of(now_secs(), local_offset()));
            let mut used = history::Familiar::default();
            let mut last = {
                let all = history::load(&dir);
                all.iter().for_each(|s| used.count(s));
                reply(Got::Apps(used.ranked()));
                if let Some(s) = history::before_restart(&all) {
                    let recent = now_secs().saturating_sub(s.at) < 3 * 86_400;
                    if recent && wm::session_started().is_some_and(|t| t > s.at) && history::mostly_gone(s, &wm::running()) {
                        reply(Got::Restart(s.clone()));
                    }
                }
                all.last().cloned()
            };
            let mut day = 0;
            for ask in rx {
                match ask {
                    Ask::Snap(installed) => {
                        let s = Snapshot::from_layout(wm::capture(&installed));
                        if s.windows.is_empty() || last.as_ref().is_some_and(|l| l.looks_like(&s)) {
                            continue;
                        }
                        let off = local_offset();
                        if let Err(e) = history::append(&dir, &s, off) {
                            reply(Got::Failed(e.to_string()));
                            continue;
                        }
                        let today = history::day_of(s.at, off);
                        if today != day {
                            history::prune(&dir, today);
                            day = today;
                        }
                        used.count(&s);
                        reply(Got::Apps(used.ranked()));
                        last = Some(s);
                    }
                    Ask::Load => reply(Got::All(history::load(&dir))),
                    Ask::Go(t) => reply(Got::Moment(t, history::at(&history::load(&dir), t).cloned())),
                    Ask::Forget => {
                        last = None;
                        used = Default::default();
                        reply(Got::Apps(vec![]));
                        reply(match history::forget(&dir) {
                            Ok(()) => Got::Forgotten,
                            Err(e) => Got::Failed(e.to_string()),
                        });
                    }
                }
            }
        })
        .expect("the history thread could not start");
    tx
}
