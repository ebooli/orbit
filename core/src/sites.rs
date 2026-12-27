use serde_json::Value;

/// Turns what someone typed into an http(s) address, or None if it is not one.
/// Other schemes are refused so that a saved site can never run a program.
pub fn normalize_url(input: &str) -> Option<String> {
    let s = input.trim();
    if s.is_empty() || s.chars().any(|c| c.is_whitespace() || c.is_control() || c == '"' || c == '<' || c == '>') {
        return None;
    }
    let lower = s.to_ascii_lowercase();
    let (full, host_start) = if lower.starts_with("https://") {
        (s.to_string(), 8)
    } else if lower.starts_with("http://") {
        (s.to_string(), 7)
    } else if lower.contains("://") {
        return None;
    } else if lower.starts_with("localhost") {
        (format!("http://{s}"), 7)
    } else {
        (format!("https://{s}"), 8)
    };
    let authority = full[host_start..].split(['/', '?', '#']).next()?;
    let host_port = authority.rsplit('@').next()?;
    let (host, port) = host_port.split_once(':').map_or((host_port, None), |(h, p)| (h, Some(p)));
    if port.is_some_and(|p| p.parse::<u16>().is_err()) || host.is_empty() {
        return None;
    }
    let labels_ok = host.split('.').all(|l| {
        !l.is_empty() && !l.starts_with('-') && !l.ends_with('-') && l.chars().all(|c| c.is_alphanumeric() || c == '-')
    });
    let tld_ok = host.eq_ignore_ascii_case("localhost")
        || host.parse::<std::net::Ipv4Addr>().is_ok()
        || host.rsplit_once('.').is_some_and(|(_, t)| t.chars().count() >= 2 && t.chars().all(|c| c.is_alphabetic()) || t_is_punycode(host));
    (labels_ok && tld_ok).then_some(full)
}

fn t_is_punycode(host: &str) -> bool {
    host.rsplit('.').next().is_some_and(|t| t.to_ascii_lowercase().starts_with("xn--"))
}

pub fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |x| x.1);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    host.strip_prefix("www.").unwrap_or(host)
}

/// Reads the `Bookmarks` file used by Chrome, Edge, Brave and other Chromium browsers.
pub fn chromium_bookmarks(json: &str) -> Vec<(String, String)> {
    fn walk(v: &Value, out: &mut Vec<(String, String)>, depth: usize) {
        if depth > 64 {
            return;
        }
        if v["type"] == "url" {
            if let (Some(n), Some(u)) = (v["name"].as_str(), v["url"].as_str()) {
                if let Some(u) = normalize_url(u) {
                    let name = if n.trim().is_empty() { host_of(&u).to_string() } else { n.trim().to_string() };
                    out.push((name, u));
                }
            }
        }
        if let Some(children) = v["children"].as_array() {
            children.iter().for_each(|c| walk(c, out, depth + 1));
        }
    }
    let mut out = Vec::new();
    if let Ok(v) = serde_json::from_str::<Value>(json) {
        if let Some(roots) = v["roots"].as_object() {
            roots.values().for_each(|r| walk(r, &mut out, 0));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_addresses() {
        assert_eq!(normalize_url(" github.com/rust ").unwrap(), "https://github.com/rust");
        assert_eq!(normalize_url("http://a.co:8080/x?y=1").unwrap(), "http://a.co:8080/x?y=1");
        assert_eq!(normalize_url("localhost:3000").unwrap(), "http://localhost:3000");
        assert_eq!(normalize_url("192.168.0.1").unwrap(), "https://192.168.0.1");
        assert!(normalize_url("bücher.de").is_some());
    }
    #[test]
    fn refuses_everything_else() {
        for s in ["", "notes", "hello world.com", "file:///c:/x.exe", "javascript:alert(1)", "ms-settings://x", "a..b", "x.1", "\"a.com\"", "https://"] {
            assert!(normalize_url(s).is_none(), "{s}");
        }
    }
    #[test]
    fn reads_nested_bookmarks() {
        let j = r#"{"roots":{"bookmark_bar":{"type":"folder","children":[{"type":"url","name":"Rust","url":"https://rust-lang.org/"},
        {"type":"folder","children":[{"type":"url","name":"","url":"https://www.example.com/a"},{"type":"url","name":"bad","url":"javascript:void(0)"}]}]},"sync":1}}"#;
        assert_eq!(chromium_bookmarks(j), vec![("Rust".into(), "https://rust-lang.org/".into()), ("example.com".into(), "https://www.example.com/a".into())]);
        assert!(chromium_bookmarks("{oops").is_empty());
    }
}
