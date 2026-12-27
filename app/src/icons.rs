//! Loads app and file icons on a background thread, since the shell can take a while.
use crate::shell::{self, Pixels};
use crate::util::com_init;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, Sender};

type Loaded = (String, Option<Pixels>);

pub struct Icons {
    ask: Sender<String>,
    got: Receiver<Loaded>,
    cache: RefCell<HashMap<String, Option<Rc<Pixels>>>>,
}

impl Icons {
    pub fn start(notify: impl Fn() + Send + 'static) -> Icons {
        let (ask, questions) = channel::<String>();
        let (tx, got) = channel();
        std::thread::Builder::new()
            .name("icons".into())
            .spawn(move || {
                com_init();
                for key in questions {
                    let px = shell::icon(&key, 64);
                    if tx.send((key, px)).is_err() {
                        break;
                    }
                    notify();
                }
            })
            .expect("the icon thread could not start");
        Icons { ask, got, cache: Default::default() }
    }

    /// Returns the icon if it is ready, and asks for it if it is not.
    pub fn get(&self, target: &str) -> Option<Rc<Pixels>> {
        if let Some(px) = self.cache.borrow().get(target) {
            return px.clone();
        }
        self.cache.borrow_mut().insert(target.to_string(), None);
        let _ = self.ask.send(target.to_string());
        None
    }

    pub fn collect(&self) {
        let mut c = self.cache.borrow_mut();
        for (k, px) in self.got.try_iter() {
            c.insert(k, px.map(Rc::new));
        }
    }

    pub fn clear(&self) {
        self.cache.borrow_mut().clear();
    }
}
