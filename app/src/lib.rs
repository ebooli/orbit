#![cfg(windows)]
//! Orbit's Windows side. `orbit-core` holds everything that does not need Windows.
pub mod app;
pub mod clipboard;
pub mod gfx;
pub mod icons;
pub mod index;
pub mod map;
pub mod palette;
pub mod settings;
pub mod shell;
pub mod tray;
pub mod ui;
pub mod util;
pub mod wm;
