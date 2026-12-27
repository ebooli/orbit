//! "When this happens, arrange my windows like that."
use crate::matching::same_app;
use crate::model::AppRef;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum When {
    AppOpens(AppRef),
    Monitors(usize),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Trigger {
    pub id: String,
    pub when: When,
    /// Id of the workspace to restore.
    pub workspace: String,
    /// Return to the earlier layout when the app closes.
    #[serde(default)]
    pub put_back: bool,
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TriggerFile {
    pub triggers: Vec<Trigger>,
}

impl TriggerFile {
    pub fn for_app(&self, app: &AppRef) -> Option<&Trigger> {
        self.triggers.iter().find(|t| t.enabled && matches!(&t.when, When::AppOpens(a) if same_app(a, app)))
    }
    pub fn watches_apps(&self) -> bool {
        self.triggers.iter().any(|t| t.enabled && matches!(t.when, When::AppOpens(_)))
    }
    pub fn for_monitors(&self, n: usize) -> Option<&Trigger> {
        self.triggers.iter().find(|t| t.enabled && t.when == When::Monitors(n))
    }
}

/// Fires once per change of monitor count, however many messages Windows sends about it.
#[derive(Debug)]
pub struct MonitorWatch {
    count: usize,
}

impl MonitorWatch {
    pub fn new(count: usize) -> Self {
        Self { count }
    }
    pub fn changed(&mut self, now: usize) -> bool {
        // Zero is reported for a moment while displays are being reconfigured.
        now != 0 && std::mem::replace(&mut self.count, now) != now
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn picks_enabled_matches() {
        let app = |e: &str| AppRef { exe: e.into(), ..Default::default() };
        let t = |id: &str, when, enabled| Trigger { id: id.into(), when, workspace: "w".into(), put_back: true, enabled };
        let f = TriggerFile {
            triggers: vec![t("off", When::AppOpens(app(r"C:\g\game.exe")), false), t("on", When::AppOpens(app(r"C:\g\game.exe")), true), t("m", When::Monitors(2), true)],
        };
        assert_eq!(f.for_app(&app(r"D:\new\GAME.exe")).unwrap().id, "on");
        assert!(f.for_app(&app("other.exe")).is_none());
        assert_eq!(f.for_monitors(2).unwrap().id, "m");
        assert!(f.for_monitors(3).is_none());
        let back: TriggerFile = serde_json::from_str(&serde_json::to_string(&f).unwrap()).unwrap();
        assert_eq!(back, f);
    }
    #[test]
    fn monitor_changes_fire_once() {
        let mut m = MonitorWatch::new(1);
        assert!(!m.changed(1) && m.changed(2) && !m.changed(2) && !m.changed(0) && !m.changed(2) && m.changed(1));
    }
}
