//! Fuzzy search over everything Orbit knows about.
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Kind {
    Workspace,
    App,
    Site,
    Recent,
    File,
    Folder,
    Command,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    #[default]
    All,
    Apps,
    Files,
    Sites,
    Workspaces,
}

impl Scope {
    pub const LIST: [Scope; 5] = [Scope::All, Scope::Apps, Scope::Files, Scope::Sites, Scope::Workspaces];
    pub fn label(self) -> &'static str {
        match self {
            Scope::All => "All",
            Scope::Apps => "Apps",
            Scope::Files => "Files",
            Scope::Sites => "Sites",
            Scope::Workspaces => "Workspaces",
        }
    }
    pub fn allows(self, k: Kind) -> bool {
        match self {
            Scope::All => true,
            Scope::Apps => k == Kind::App,
            Scope::Files => matches!(k, Kind::File | Kind::Folder | Kind::Recent),
            Scope::Sites => k == Kind::Site,
            Scope::Workspaces => k == Kind::Workspace,
        }
    }
}

/// Kept small on purpose: a large folder can add tens of thousands of these.
#[derive(Clone, Debug)]
pub struct Item {
    pub kind: Kind,
    pub title: Box<str>,
    folded: Option<Box<str>>,
    /// Shown under the title. For files this is the containing folder, shared between siblings.
    pub detail: Arc<str>,
    target: Option<Box<str>>,
    mask: u64,
}

impl Item {
    pub fn new(kind: Kind, title: &str, detail: impl Into<Arc<str>>, target: &str) -> Self {
        Self::build(kind, title, detail.into(), Some(target.into()))
    }
    /// A file or folder whose path is `dir\name`.
    pub fn file(kind: Kind, name: &str, dir: Arc<str>) -> Self {
        Self::build(kind, name, dir, None)
    }
    fn build(kind: Kind, title: &str, detail: Arc<str>, target: Option<Box<str>>) -> Self {
        let f = fold(title);
        let mask = mask(&f);
        Item { kind, folded: (f != title).then(|| f.into()), title: title.into(), detail, target, mask }
    }
    pub fn target(&self) -> String {
        match &self.target {
            Some(t) => t.to_string(),
            None if self.detail.ends_with('\\') => format!("{}{}", self.detail, self.title),
            None => format!("{}\\{}", self.detail, self.title),
        }
    }
    fn hay(&self) -> &str {
        self.folded.as_deref().unwrap_or(&self.title)
    }
}

fn fold_char(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    match c.to_lowercase().next().unwrap_or(c) {
        'à'..='å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'č' => 'c',
        'è'..='ë' | 'ē' | 'ę' | 'ě' => 'e',
        'ì'..='ï' | 'ī' => 'i',
        'ñ' | 'ń' | 'ň' => 'n',
        'ò'..='ö' | 'ø' | 'ō' | 'ő' => 'o',
        'ù'..='ü' | 'ū' | 'ů' | 'ű' => 'u',
        'ý' | 'ÿ' => 'y',
        'ś' | 'š' => 's',
        'ź' | 'ż' | 'ž' => 'z',
        'ł' => 'l',
        c => c,
    }
}

/// Lowercases and strips common accents, one character in for one character out.
pub fn fold(s: &str) -> String {
    s.chars().map(fold_char).collect()
}

fn mask(s: &str) -> u64 {
    s.chars().fold(0, |m, c| {
        m | match c {
            'a'..='z' => 1 << (c as u32 - 'a' as u32),
            '0'..='9' => 1 << (26 + c as u32 - '0' as u32),
            c if c.is_ascii() => 0,
            c => 1 << (40 + c as u32 % 24),
        }
    })
}

fn is_boundary(prev: Option<char>, cur: char) -> bool {
    match prev {
        None => true,
        Some(p) => !p.is_alphanumeric() || (p.is_lowercase() && cur.is_uppercase()) || (p.is_alphabetic() && cur.is_numeric()),
    }
}

/// Scores one folded needle against a title. Positions are character indices.
fn match_title(title: &str, hay: &str, needle: &str, want_pos: bool) -> Option<(i32, Vec<usize>)> {
    let span = |byte: usize| {
        let start = hay[..byte].chars().count();
        if want_pos { (start..start + needle.chars().count()).collect() } else { vec![] }
    };
    if hay == needle {
        return Some((1000, span(0)));
    }
    if hay.starts_with(needle) {
        return Some((900, span(0)));
    }
    // Substring, preferring one that starts a word.
    let mut first = None;
    for (b, _) in hay.match_indices(needle) {
        first.get_or_insert(b);
        let ci = hay[..b].chars().count();
        let mut it = title.chars().skip(ci.saturating_sub(1));
        let prev = if ci == 0 { None } else { it.next() };
        if it.next().is_some_and(|c| is_boundary(prev, c)) {
            return Some((800, span(b)));
        }
    }
    let n: Vec<char> = needle.chars().collect();
    if n.len() < 2 {
        return first.map(|b| (450, span(b)));
    }
    // Initials: "vsc" finds "Visual Studio Code".
    let (mut k, mut pos, mut prev, mut words) = (0, vec![], None, 0);
    for (i, (c, f)) in title.chars().zip(hay.chars()).enumerate() {
        if is_boundary(prev, c) && c.is_alphanumeric() {
            words += 1;
            if k < n.len() && f == n[k] {
                pos.push(i);
                k += 1;
            }
        }
        prev = Some(c);
    }
    if k == n.len() {
        return Some((if words == n.len() { 780 } else { 740 }, pos));
    }
    if let Some(b) = first {
        return Some((600, span(b)));
    }
    if n.len() < 3 {
        return None;
    }
    // Loose subsequence, tightened from the end so gaps are as small as possible.
    let h: Vec<char> = hay.chars().collect();
    let mut k = 0;
    let end = h.iter().position(|&c| {
        if c == n[k] {
            k += 1;
        }
        k == n.len()
    })?;
    let (mut k, mut pos) = (n.len(), vec![0; n.len()]);
    for i in (0..=end).rev() {
        if h[i] == n[k - 1] {
            k -= 1;
            pos[k] = i;
            if k == 0 {
                break;
            }
        }
    }
    let gaps = (pos[n.len() - 1] - pos[0] + 1 - n.len()) as i32;
    // Without these limits short queries match almost any long title.
    let before = title.chars().nth(pos[0].wrapping_sub(1));
    let starts_word = title.chars().nth(pos[0]).is_some_and(|c| is_boundary(before, c));
    if gaps as usize > n.len() || !starts_word {
        return None;
    }
    Some((420 - gaps * 20 - (pos[0] as i32).min(20), pos))
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct Use {
    pub count: u32,
    pub last: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Usage {
    pub items: HashMap<String, Use>,
    /// Up to 100 for apps that are often open, however they were started. Worked out anew each time.
    #[serde(skip)]
    pub familiar: HashMap<String, i32>,
}

impl Usage {
    pub fn record(&mut self, target: &str, now: u64) {
        let u = self.items.entry(target.to_string()).or_default();
        u.count = u.count.saturating_add(1);
        u.last = now;
        if self.items.len() > 500 {
            if let Some(k) = self.items.iter().min_by_key(|(_, u)| u.last).map(|(k, _)| k.clone()) {
                self.items.remove(&k);
            }
        }
    }
    /// 0 to 160: how often, faded by how long ago.
    pub fn boost(&self, target: &str, now: u64) -> i32 {
        self.items.get(target).map_or(0, |u| {
            let days = now.saturating_sub(u.last) as f32 / 86_400.0;
            (((u.count as f32).ln_1p() * 60.0).min(160.0) / (1.0 + days / 14.0)) as i32
        })
    }
}

/// Windows lists dozens of its own maintenance tools as apps. They can be found by name, but
/// hardly anyone wants them suggested.
fn is_system_tool(target: &str) -> bool {
    const PLACES: [&str; 5] = [
        "microsoft.autogenerated.",
        "{1ac14e77-02e7-4e5d-b744-2eb1ae5198b7}", // System32
        "{d65231b0-b2f1-4857-a4ce-a8e7c6ea7d27}", // SysWOW64
        "{f38bf404-1d43-42f2-9305-67de0b28fc23}", // Windows
        r"\administrative tools\",
    ];
    let t = target.to_lowercase();
    PLACES.iter().any(|p| t.contains(p))
}

#[derive(Clone, Debug)]
pub struct Hit {
    pub item: Item,
    pub score: i32,
    /// Character positions in the title to emphasise.
    pub marks: Vec<usize>,
}

fn kind_bias(k: Kind) -> i32 {
    match k {
        Kind::Workspace => 60,
        Kind::App => 50,
        Kind::Site => 25,
        Kind::Recent => 20,
        Kind::Command => 10,
        Kind::Folder => 5,
        Kind::File => 0,
    }
}

/// Siblings share one folder string, so folding it once per folder saves most of the work.
#[derive(Default)]
struct DetailCache {
    of: Option<Arc<str>>,
    folded: String,
}

impl DetailCache {
    fn get(&mut self, d: &Arc<str>) -> &str {
        if !self.of.as_ref().is_some_and(|o| Arc::ptr_eq(o, d)) {
            self.folded = fold(d);
            self.of = Some(d.clone());
        }
        &self.folded
    }
}

fn score_item(it: &Item, whole: &str, tokens: &[(&str, u64)], cache: &mut DetailCache, want_pos: bool) -> Option<(i32, Vec<usize>)> {
    let all = tokens.iter().fold(0, |m, t| m | t.1);
    if it.mask & all == all {
        if let Some(m) = match_title(&it.title, it.hay(), whole, want_pos) {
            return Some(m);
        }
    }
    if tokens.len() < 2 {
        // A site is often remembered by its address.
        return (it.kind == Kind::Site && whole.len() > 1 && cache.get(&it.detail).contains(whole)).then_some((500, vec![]));
    }
    let (mut total, mut marks, mut in_title) = (0, vec![], false);
    for (t, need) in tokens {
        let hit = if it.mask & need == *need { match_title(&it.title, it.hay(), t, want_pos) } else { None };
        if let Some((s, p)) = hit {
            total += s;
            marks.extend(p);
            in_title = true;
        } else if cache.get(&it.detail).contains(t) {
            total += 300;
        } else {
            return None;
        }
    }
    marks.sort_unstable();
    marks.dedup();
    in_title.then_some((total / tokens.len() as i32 - 20, marks))
}

/// Ranks `items` for `query`. With an empty query, suggests workspaces and what is used most.
pub fn search<'a>(items: impl Iterator<Item = &'a Item>, query: &str, scope: Scope, usage: &Usage, now: u64, limit: usize) -> Vec<Hit> {
    let q = fold(query.trim());
    let tokens: Vec<(&str, u64)> = q.split_whitespace().map(|t| (t, mask(t))).collect();
    let mut cache = DetailCache::default();
    // With several words, some may only appear in the folder, so the mask cannot rule items out.
    let need = if tokens.len() == 1 { mask(&q) } else { 0 };
    let mut found: Vec<(i32, usize, &Item)> = Vec::new();
    for (order, it) in items.enumerate().filter(|(_, i)| scope.allows(i.kind)) {
        let s = if q.is_empty() {
            let target = it.target();
            let used = usage.boost(&target, now) + usage.familiar.get(&target).unwrap_or(&0);
            match it.kind {
                Kind::Workspace => 500 + used,
                Kind::File | Kind::Folder | Kind::Command if used == 0 && scope == Scope::All => continue,
                // Once there are habits to go by, an alphabetical list of everything else is noise.
                Kind::App if used == 0 && scope == Scope::All && usage.familiar.len() > 2 => continue,
                Kind::App if used == 0 && is_system_tool(&target) => -100,
                k => used * 3 + kind_bias(k),
            }
        } else {
            if it.mask & need != need && it.kind != Kind::Site {
                continue;
            }
            let Some((s, _)) = score_item(it, &q, &tokens, &mut cache, false) else { continue };
            let known = it.kind == Kind::App && !usage.familiar.is_empty();
            let mut used = if usage.items.is_empty() { 0 } else { usage.boost(&it.target(), now) };
            if known {
                used += usage.familiar.get(&it.target()).unwrap_or(&0) / 2;
            }
            s + kind_bias(it.kind) + used - (it.title.len() as i32 / 4).min(20)
        };
        found.push((s, order, it));
    }
    let cmp = |a: &(i32, usize, &Item), b: &(i32, usize, &Item)| b.0.cmp(&a.0).then(a.1.cmp(&b.1));
    // Leave room for duplicates (a recent file is usually also in an indexed folder).
    let keep = limit * 3;
    if found.len() > keep {
        found.select_nth_unstable_by(keep, cmp);
        found.truncate(keep);
    }
    found.sort_by(cmp);
    let mut seen = Vec::new();
    let mut out = Vec::new();
    for (score, _, it) in found {
        let key = it.target().to_lowercase();
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        let marks = if q.is_empty() { vec![] } else { score_item(it, &q, &tokens, &mut cache, true).map(|m| m.1).unwrap_or_default() };
        out.push(Hit { item: it.clone(), score, marks });
        if out.len() == limit {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(t: &str) -> Item {
        Item::new(Kind::App, t, "", t)
    }
    fn titles(items: &[Item], q: &str) -> Vec<String> {
        search(items.iter(), q, Scope::All, &Usage::default(), 0, 10).iter().map(|h| h.item.title.to_string()).collect()
    }

    #[test]
    fn ranking() {
        let items = [app("Notepad++"), app("OneNote"), app("Notepad"), app("Visual Studio Code"), app("Discord")];
        assert_eq!(titles(&items, "notepad")[0], "Notepad");
        assert_eq!(titles(&items, "vsc")[0], "Visual Studio Code");
        assert_eq!(titles(&items, "code"), ["Visual Studio Code"]);
        assert_eq!(titles(&items, "note"), ["Notepad", "Notepad++", "OneNote"]);
        assert_eq!(titles(&items, "dscrd"), ["Discord"]);
        assert_eq!(titles(&items, "studio visual"), ["Visual Studio Code"]);
        assert!(titles(&items, "zzz").is_empty());
        assert!(titles(&[app("Open Orbit settings")], "note").is_empty());
    }

    #[test]
    fn marks_follow_the_match() {
        let items = [app("Visual Studio Code")];
        let h = search(items.iter(), "vsc", Scope::All, &Usage::default(), 0, 5);
        assert_eq!(h[0].marks, [0, 7, 14]);
        let h = search(items.iter(), "studio", Scope::All, &Usage::default(), 0, 5);
        assert_eq!(h[0].marks, (7..13).collect::<Vec<_>>());
    }

    #[test]
    fn accents_and_other_scripts() {
        let items = [app("Café Menü"), app("Блокнот"), app("İstanbul")];
        assert_eq!(titles(&items, "cafe"), ["Café Menü"]);
        assert_eq!(titles(&items, "блок"), ["Блокнот"]);
        for q in ["i", "ß", "日本", "\u{0301}"] {
            titles(&items, q);
        }
    }

    #[test]
    fn frequent_use_wins_ties_and_duplicates_collapse() {
        let items = [app("Slack"), app("Slab")];
        let mut u = Usage::default();
        for _ in 0..5 {
            u.record("Slab", 100);
        }
        let h = search(items.iter(), "sla", Scope::All, &u, 100, 5);
        assert_eq!(&*h[0].item.title, "Slab");
        assert!(u.boost("Slab", 100 + 86_400 * 60) < u.boost("Slab", 100));

        let dir: Arc<str> = r"C:\Docs".into();
        let two = [Item::new(Kind::Recent, "plan.txt", dir.clone(), r"c:\docs\plan.txt"), Item::file(Kind::File, "plan.txt", dir)];
        assert_eq!(titles(&two, "plan").len(), 1);
    }

    #[test]
    fn scopes_and_suggestions() {
        let items = [Item::file(Kind::File, "a.txt", "C:".into()), app("App"), Item::new(Kind::Workspace, "Coding", "", "ws:1")];
        assert_eq!(titles(&items, ""), ["Coding", "App"]);
        let f = search(items.iter(), "", Scope::Files, &Usage::default(), 0, 5);
        assert_eq!(f.len(), 1);
    }

    #[test]
    fn folder_words_narrow_files() {
        let items = [Item::file(Kind::File, "report.pdf", r"C:\Work\Acme".into()), Item::file(Kind::File, "report.pdf", r"C:\Home".into())];
        let h = search(items.iter(), "acme report", Scope::All, &Usage::default(), 0, 5);
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].item.target(), r"C:\Work\Acme\report.pdf");
    }

    #[test]
    fn suggests_apps_in_use_and_not_system_tools() {
        let app = |n: &str, id: &str| Item::new(Kind::App, n, "", &format!(r"shell:AppsFolder\{id}"));
        let all = [app("Character Map", r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\charmap.exe"), app("Chess", "Chess"), app("Chrome", "Chrome"), app("Discord", "Discord"), app("Music", "Music")];
        let names = |u: &Usage, q: &str, s| search(all.iter(), q, s, u, 0, 9).into_iter().map(|h| h.item.title.to_string()).collect::<Vec<_>>();
        let mut u = Usage::default();
        assert_eq!(names(&u, "", Scope::All).last().unwrap(), "Character Map");
        for (n, v) in [("Chrome", 90), ("Discord", 100), ("Music", 60)] {
            u.familiar.insert(format!(r"shell:AppsFolder\{n}"), v);
        }
        assert_eq!(names(&u, "", Scope::All), ["Discord", "Chrome", "Music"]);
        assert_eq!(names(&u, "", Scope::Apps).len(), 5);
        assert_eq!(names(&u, "ch", Scope::All)[0], "Chrome");
        assert_eq!(names(&u, "character", Scope::All), ["Character Map"]);
    }
}
