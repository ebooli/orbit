//! The AI helper against a stand-in for the service on this PC. No real key, nothing leaves.
#![cfg(windows)]
use orbit::ai;
use orbit_core::ai::{question, Context, Model, Step};
use std::io::{Read, Write};
use std::net::TcpListener;

fn answer(listener: &TcpListener, status: &str, body: &str) -> String {
    let (mut s, _) = listener.accept().unwrap();
    let (mut got, mut part) = (Vec::new(), [0u8; 4096]);
    loop {
        let n = s.read(&mut part).unwrap();
        got.extend_from_slice(&part[..n]);
        let text = String::from_utf8_lossy(&got).to_string();
        let Some((head, rest)) = text.split_once("\r\n\r\n") else { continue };
        let length = head.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap())).unwrap_or(0);
        if rest.len() >= length {
            write!(s, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            return text;
        }
    }
}

#[test]
fn key_and_question() {
    let dir = std::env::temp_dir().join(format!("orbit-ai-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let key = "sk-ant-test-abcdefghijklmnop";
    assert!(!ai::has_key(&dir) && ai::ask(&dir, Model::Opus, &[]).unwrap_err().contains("key"));
    ai::save_key(&dir, key).unwrap();
    let stored = std::fs::read(dir.join("ai-key.bin")).unwrap();
    assert!(!stored.windows(6).any(|w| w == b"sk-ant"), "the key must be encrypted");

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    std::env::set_var("ORBIT_AI_TEST_PORT", listener.local_addr().unwrap().port().to_string());
    let server = std::thread::spawn(move || {
        let text = serde_json::json!({ "reply": "Hi", "steps": [{ "action": "minimize_window", "window": 2 }] }).to_string();
        let good = serde_json::json!({ "stop_reason": "end_turn", "content": [{ "type": "text", "text": text }], "usage": { "input_tokens": 5, "output_tokens": 6 } });
        let asked = answer(&listener, "200 OK", &good.to_string());
        answer(&listener, "302 Found\r\nLocation: http://127.0.0.1:1/stolen", "");
        let checked = answer(&listener, "401 Unauthorized", "{}");
        (asked, checked)
    });
    let chat = [question(&Context::default(), "hide my mail")];
    let r = ai::ask(&dir, Model::Opus, &chat).unwrap();
    assert_eq!((r.answer.reply.as_str(), &r.answer.steps[..], r.tokens), ("Hi", &[Step::MinimizeWindow { window: 2 }][..], 11));
    assert!(ai::ask(&dir, Model::Opus, &chat).unwrap_err().contains("302"), "redirects must not be followed");
    assert!(ai::check(&dir, Model::Haiku).unwrap_err().contains("not accepted"));
    let (asked, checked) = server.join().unwrap();
    assert!(asked.starts_with("POST /v1/messages ") && asked.contains(&format!("x-api-key: {key}")) && asked.contains("hide my mail"));
    assert!(checked.starts_with("GET /v1/models/claude-haiku-5-5 "));

    ai::remove_key(&dir).unwrap();
    assert!(!ai::has_key(&dir));
    std::fs::remove_dir_all(dir).unwrap();
}
