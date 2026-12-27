//! JSON files that survive crashes and corruption.
use serde::{de::DeserializeOwned, Serialize};
use std::{fs, io::{self, Write}, path::{Path, PathBuf}};

fn sibling(path: &Path, ext: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(ext);
    s.into()
}

/// Loads `path`, falling back to the previous good copy. A damaged file is kept as `.damaged`.
pub fn load<T: DeserializeOwned + Default>(path: &Path) -> T {
    let read = |p: &Path| -> Option<T> { serde_json::from_slice(&fs::read(p).ok()?).ok() };
    if let Some(v) = read(path) {
        return v;
    }
    if path.exists() {
        let _ = fs::copy(path, sibling(path, ".damaged"));
    }
    read(&sibling(path, ".bak")).unwrap_or_default()
}

/// Writes to a temporary file, flushes it, then swaps it in, keeping the old copy as `.bak`.
pub fn save<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = sibling(path, ".tmp");
    let mut f = fs::File::create(&tmp)?;
    f.write_all(&serde_json::to_vec_pretty(value)?)?;
    f.sync_all()?;
    drop(f);
    // Only a readable file may replace the backup.
    if fs::read(path).ok().is_some_and(|b| serde_json::from_slice::<serde_json::Value>(&b).is_ok()) {
        let _ = fs::copy(path, sibling(path, ".bak"));
    }
    fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Settings;

    #[test]
    fn saves_recovers_and_defaults() {
        let dir = std::env::temp_dir().join(format!("orbit-store-{}", std::process::id()));
        let p = dir.join("s.json");
        assert_eq!(load::<Settings>(&p), Settings::default());
        let a = Settings { accent: "#aaaaaa".into(), ..Default::default() };
        let b = Settings { accent: "#bbbbbb".into(), ..Default::default() };
        save(&p, &a).unwrap();
        save(&p, &b).unwrap();
        assert_eq!(load::<Settings>(&p), b);
        fs::write(&p, b"{\"accent\": \"#b").unwrap(); // power loss mid-write
        assert_eq!(load::<Settings>(&p), a);
        assert!(sibling(&p, ".damaged").exists());
        // Saving over a damaged file must not destroy the good backup.
        save(&p, &b).unwrap();
        fs::write(&p, b"").unwrap();
        assert_eq!(load::<Settings>(&p), a);
        fs::remove_dir_all(dir).unwrap();
    }
}
