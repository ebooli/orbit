//! Prints what Orbit sees: `inspect apps|windows|recent|shortcut LNK TARGET`.
#[cfg(not(windows))]
fn main() {}
#[cfg(windows)]
fn main() {
    use orbit::{shell, util, wm};
    util::com_init();
    let a: Vec<String> = std::env::args().skip(1).collect();
    match a.first().map(String::as_str) {
        Some("apps") => {
            let t = std::time::Instant::now();
            let apps = shell::installed_apps();
            println!("{} apps in {:?}", apps.len(), t.elapsed());
            apps.iter().take(60).for_each(|x| println!("{x:?}"));
        }
        Some("recent") => shell::recent_files(20).iter().for_each(|p| println!("{}", p.display())),
        Some("shortcut") => shell::create_shortcut(a[1].as_ref(), a[2].as_ref(), "").unwrap(),
        _ => println!("{}", serde_json::to_string_pretty(&wm::capture(&shell::installed_apps())).unwrap()),
    }
}
