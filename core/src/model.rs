use crate::project::Project;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self { left, top, right, bottom }
    }
    pub fn width(&self) -> i32 {
        self.right - self.left
    }
    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }
    pub fn center(&self) -> (i32, i32) {
        (self.left + self.width() / 2, self.top + self.height() / 2)
    }
    pub fn overlap(&self, o: &Rect) -> i64 {
        let w = (self.right.min(o.right) - self.left.max(o.left)).max(0) as i64;
        let h = (self.bottom.min(o.bottom) - self.top.max(o.top)).max(0) as i64;
        w * h
    }
    /// True when every edge is within `tolerance` pixels of the other rectangle.
    pub fn close_to(&self, o: &Rect, tolerance: i32) -> bool {
        (self.left - o.left).abs() <= tolerance
            && (self.top - o.top).abs() <= tolerance
            && (self.right - o.right).abs() <= tolerance
            && (self.bottom - o.bottom).abs() <= tolerance
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Monitor {
    /// Hardware interface path. Survives reboots and display renumbering.
    pub id: String,
    /// `\\.\DISPLAY1` style name. Can be renumbered by Windows.
    pub device: String,
    pub bounds: Rect,
    pub work: Rect,
    pub dpi: u32,
    pub primary: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShowState {
    #[default]
    Normal,
    Maximized,
    Minimized,
}

/// What identifies an application across runs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppRef {
    pub name: String,
    pub exe: String,
    /// Application User Model ID. The only stable identity for Store apps.
    pub aumid: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedWindow {
    pub app: AppRef,
    pub args: String,
    pub class: String,
    pub title: String,
    /// Set for File Explorer windows.
    pub folder: Option<String>,
    /// Restored (non-maximized) rectangle in physical screen pixels.
    pub rect: Rect,
    pub state: ShowState,
    /// Index into `Workspace::monitors`.
    pub monitor: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Workspace {
    pub id: String,
    pub name: String,
    pub monitors: Vec<Monitor>,
    /// Front-most window first.
    pub windows: Vec<SavedWindow>,
    pub minimize_others: bool,
    pub saved_at: u64,
    /// What else happens when this opens.
    #[serde(skip_serializing_if = "Project::is_empty")]
    pub project: Project,
    /// Made by showing Orbit what to do, so it only holds what was opened or moved.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub routine: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkspaceFile {
    pub workspaces: Vec<Workspace>,
}
