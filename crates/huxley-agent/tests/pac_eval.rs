//! `huxley-agent pac-eval` (macOS, sc-288): the child the network process
//! runs to have CFNetwork evaluate a PAC file.
#![cfg(target_os = "macos")]

use std::io::Write as _;
use std::process::{Command, Stdio};

fn eval(script: &str, url: &str) -> (bool, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_huxley-agent"))
        .args(["pac-eval", "--url", url])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(script.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

#[test]
fn the_child_answers_for_the_gateway() {
    let script = r#"
        function FindProxyForURL(url, host) {
            if (dnsDomainIs(host, ".example.com") && url.substring(0, 6) == "https:")
                return "PROXY proxy.corp:3128; SOCKS socks.corp:1080; DIRECT";
            return "DIRECT";
        }"#;
    assert_eq!(
        eval(script, "https://agents.example.com:8444/"),
        (
            true,
            "PROXY proxy.corp:3128\nSOCKS socks.corp:1080\nDIRECT\n".into()
        )
    );
    assert_eq!(
        eval(script, "https://agents.other.net:8444/"),
        (true, "DIRECT\n".into())
    );
    let big = "x".repeat(huxley_agent::pac::MAX_SCRIPT + 1);
    assert!(!eval(&big, "https://agents.example.com/").0, "over 1 MiB");
}
