//! End-to-end for `phimint doctor`'s verdict — the contract behind the CI
//! gate (main.rs maps the bool onto the exit code: clean → 0, failed → 1).
//!
//! A real HTTP stub stands in for the provider: the free rings talk to it
//! exactly as they would to a live endpoint.

use std::io::{Read, Write};
use std::net::TcpListener;

use phimint::model::doctor_cmd::{Probe, run_cli};

/// A minimal HTTP stub answering every request with one canned response.
/// Returns the base_url to point a config at.
fn stub(status_line: &str, body: &str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    let response = format!(
        "HTTP/1.1 {status_line}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut sock) = stream else { continue };
            let mut buf = [0u8; 8192];
            let _ = sock.read(&mut buf);
            let _ = sock.write_all(response.as_bytes());
            let _ = sock.flush();
        }
    });
    format!("http://{addr}")
}

fn config_file(base_url: &str, raw: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    let content = if raw.is_empty() {
        format!(r#"{{ "base_url": "{base_url}", "api_key": "sk-test", "main": "test-model" }}"#)
    } else {
        raw.to_string()
    };
    std::fs::write(dir.path().join("config.json"), content).expect("write config");
    dir
}

fn probe() -> Probe {
    Probe {
        tier: "main".to_string(),
        full: false,
        tool_call: false,
    }
}

/// protects: a clean endpoint is exit 0 — the gate passes when every ring
/// held (the free rings here: offline + catalog with the model listed).
/// fails_when: a working endpoint reads as a failure, or a note fails the
/// gate. no_claim: the paid rings (the engine's fixtures own those).
#[tokio::test]
async fn a_clean_endpoint_reads_as_exit_zero() {
    let base = stub(
        "200 OK",
        r#"{"object":"list","data":[{"id":"test-model"}]}"#,
    );
    let dir = config_file(&base, "");
    let path = dir.path().join("config.json");

    let (report, ok) = run_cli(path.to_str(), None, &probe()).await;
    assert!(ok, "{}", report.render());
    assert!(
        report.render().contains("result: ok"),
        "{}",
        report.render()
    );
}

/// protects: a rejected key is exit 1 with the 401 breakpoint named — the
/// gate fails exactly when the endpoint refuses the credential, and the
/// report says which link broke instead of leaving the guess to the user.
/// fails_when: the run passes, or the breakpoint is missing from the report.
/// no_claim: how the TUI renders the same report (it prints the same text).
#[tokio::test]
async fn a_rejected_key_reads_as_exit_one_naming_the_401_breakpoint() {
    let base = stub(
        "401 Unauthorized",
        r#"{"error":{"message":"Invalid API key"}}"#,
    );
    let dir = config_file(&base, "");
    let path = dir.path().join("config.json");

    let (report, ok) = run_cli(path.to_str(), None, &probe()).await;
    assert!(!ok, "a rejected key must fail the gate");
    assert!(
        report.render().contains("breakpoint: 401/403 key rejected"),
        "{}",
        report.render()
    );
}

/// protects: a config that does not parse is its own diagnosis (the offline
/// ring's "config 解析" half) — exit 1 naming the parse error, never a panic
/// and never a half-probe.
/// fails_when: the runner crashes on a broken file or exits 0.
/// no_claim: which config errors the app itself refuses at boot.
#[tokio::test]
async fn a_config_that_does_not_parse_reads_as_exit_one() {
    let dir = config_file("", "{ this is not json");
    let path = dir.path().join("config.json");

    let (report, ok) = run_cli(path.to_str(), None, &probe()).await;
    assert!(!ok);
    assert!(
        report.render().contains("config does not parse"),
        "{}",
        report.render()
    );
}
