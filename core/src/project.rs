//! What a workspace changes besides windows: files and websites it opens, and how the PC looks
//! and sounds while it is in use.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Sound {
    /// The id Windows gives an output device.
    pub id: String,
    pub name: String,
}

/// Anything left empty stays as it is.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Project {
    /// Files, folders and web addresses, in the order they open.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub open: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wallpaper: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sound: Option<Sound>,
}

impl Project {
    pub fn is_empty(&self) -> bool {
        *self == Project::default()
    }

    /// Adds something to open unless it is there already.
    pub fn add(&mut self, item: &str) -> bool {
        let new = !item.is_empty() && !self.open.iter().any(|o| same_item(o, item));
        if new {
            self.open.push(item.into());
        }
        new
    }
}

/// Paths ignore case on Windows. Web addresses do not.
pub fn same_item(a: &str, b: &str) -> bool {
    let trim = |s: &str| s.trim_end_matches(['\\', '/']).to_string();
    if is_url(a) || is_url(b) { trim(a) == trim(b) } else { trim(a).to_lowercase() == trim(b).to_lowercase() }
}

pub fn is_url(item: &str) -> bool {
    let start = item.get(..8).unwrap_or(item).to_ascii_lowercase();
    start.starts_with("http://") || start.starts_with("https://")
}

/// A short name for a file, folder or website.
pub fn label(item: &str) -> &str {
    if is_url(item) {
        return crate::sites::host_of(item);
    }
    let end = item.trim_end_matches('\\');
    end.rsplit('\\').next().filter(|s| !s.is_empty()).unwrap_or(item)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Workspace;
    #[test]
    fn items() {
        let mut p = Project::default();
        assert!(p.add(r"C:\Work\Plan.docx") && !p.add(r"c:\work\plan.DOCX") && p.add("https://a.com/B") && p.add("https://a.com/b") && !p.add(""));
        assert_eq!(label(r"C:\Work\Plan.docx"), "Plan.docx");
        assert_eq!(label(r"C:\Work\"), "Work");
        assert_eq!(label(r"D:\"), "D:");
        assert_eq!(label("https://github.com/x"), "github.com");
    }
    #[test]
    fn older_workspaces_load_and_plain_ones_stay_small() {
        let w: Workspace = serde_json::from_str(r#"{"id":"1","name":"Old"}"#).unwrap();
        assert!(w.project.is_empty() && !w.routine);
        assert!(!serde_json::to_string(&w).unwrap().contains("project"));
    }
}
