//! cargo run --release -p orbit-core --example bench
use orbit_core::search::*;
use std::{sync::Arc, time::Instant};
fn main() {
    let words = ["report", "budget", "Invoice", "photo", "Design", "notes", "final", "draft", "meeting", "client"];
    let mut items = Vec::new();
    for d in 0..600 {
        let dir: Arc<str> = format!(r"C:\Users\me\Documents\Project {d}").into();
        for f in 0..100 {
            items.push(Item::file(Kind::File, &format!("{} {} {f}.docx", words[(d + f) % 10], words[(d * 7 + f / 10) % 10]), dir.clone()));
        }
    }
    let usage = Usage::default();
    for q in ["r", "re", "report", "rprt", "client notes", "project 42 budget", "zzzz"] {
        let t = Instant::now();
        let mut n = 0;
        for _ in 0..20 {
            n = search(items.iter(), q, Scope::All, &usage, 0, 40).len();
        }
        println!("{:>6.2} ms  {:>2} hits  {q:?} over {} items", t.elapsed().as_secs_f64() * 50.0, n, items.len());
    }
}
