//! Proxy auto-config (PAC) files on macOS (sc-288), for the network
//! process. Windows has WinHTTP do all of this; here the agent does the
//! same in three steps, each bounded:
//!
//! 1. **Fetch** the file with the system's `curl`, the way WinHTTP does:
//!    straight to the server (no proxy), `http`/`https` only (redirects
//!    too, at most 3), no credentials, at most 1 MiB, 10 seconds. `https`
//!    is checked against the system's trust store.
//! 2. **Evaluate** it in a child process (`huxley-agent pac-eval`) with
//!    CFNetwork, the system's own PAC engine (`huxley-agent-macos`), so the
//!    agent carries no JavaScript engine. The child is killed after 15
//!    seconds: a script can loop forever.
//! 3. **Read** the answer: the HTTP proxies up to the first `DIRECT`.
//!    SOCKS proxies are skipped (the agent only speaks `CONNECT`).
//!
//! Nothing a PAC file says is trusted beyond choosing a route: the
//! gateway's TLS runs end to end inside the tunnel and checks the pinned
//! CA, and credentials from agent.toml never go to a proxy found here.

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use huxley_agent_proto::client::Proxy;

/// The largest PAC file read.
pub const MAX_SCRIPT: usize = 1024 * 1024;
/// How long fetching the file may take.
const FETCH_TIMEOUT: Duration = Duration::from_secs(10);
/// How long CFNetwork gets to answer, in the child.
pub const EVAL_TIMEOUT: Duration = Duration::from_secs(10);
/// When the child is killed, whatever it's doing.
#[cfg(target_os = "macos")]
const CHILD_TIMEOUT: Duration = Duration::from_secs(15);
/// The most of the child's answer read.
#[cfg(target_os = "macos")]
const MAX_ANSWER: usize = 64 * 1024;

/// The proxies the PAC file at `pac_url` gives for `target` (a URL), in
/// order; empty means go direct. Blocking: call it off the async runtime.
#[cfg(target_os = "macos")]
pub fn proxies(pac_url: &str, target: &str) -> Result<Vec<Proxy>, String> {
    let script = fetch(pac_url, MAX_SCRIPT, FETCH_TIMEOUT)?;
    let exe = std::env::current_exe().map_err(|e| format!("couldn't find the agent: {e}"))?;
    let mut child = Command::new(exe);
    child.args(["pac-eval", "--url", target]);
    let out = run(child, script.as_bytes(), MAX_ANSWER, CHILD_TIMEOUT)?;
    Ok(answer(&String::from_utf8_lossy(&out)))
}

/// `huxley-agent pac-eval`: the script on stdin, one line per entry on
/// stdout (`PROXY host:port`, `SOCKS host:port`, `DIRECT`).
#[cfg(target_os = "macos")]
pub fn eval_main(url: &str) -> anyhow::Result<()> {
    use huxley_agent_macos::Entry;
    let mut script = String::new();
    std::io::stdin()
        .take(MAX_SCRIPT as u64 + 1)
        .read_to_string(&mut script)?;
    anyhow::ensure!(script.len() <= MAX_SCRIPT, "the PAC file is over 1 MiB");
    let entries = huxley_agent_macos::evaluate(&script, url, EVAL_TIMEOUT)?;
    let mut out = std::io::stdout().lock();
    for entry in entries {
        match entry {
            Entry::Direct => writeln!(out, "DIRECT")?,
            Entry::Proxy(a) => writeln!(out, "PROXY {a}")?,
            Entry::Socks(a) => writeln!(out, "SOCKS {a}")?,
        }
    }
    Ok(())
}

/// The PAC file at `url`, fetched with `curl` (see the module docs).
pub(crate) fn fetch(url: &str, limit: usize, timeout: Duration) -> Result<String, String> {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(format!(
            "{url}: PAC files are fetched over http or https only"
        ));
    }
    let secs = timeout.as_secs().max(1).to_string();
    let mut curl = Command::new("/usr/bin/curl");
    curl.env_clear().args([
        "-q",
        "--silent",
        "--show-error",
        "--fail",
        "--noproxy",
        "*",
        "--proto",
        "=http,https",
        "--proto-redir",
        "=http,https",
        "--location",
        "--max-redirs",
        "3",
        "--connect-timeout",
        &secs,
        "--max-time",
        &secs,
        "--max-filesize",
        &limit.to_string(),
        "--",
        url,
    ]);
    let body = run(curl, &[], limit, timeout + Duration::from_secs(2))
        .map_err(|e| format!("couldn't fetch the PAC file {url}: {e}"))?;
    Ok(String::from_utf8_lossy(&body).into_owned())
}

/// The proxies in a `pac-eval` answer, up to the first `DIRECT`.
pub(crate) fn answer(text: &str) -> Vec<Proxy> {
    let mut found = Vec::new();
    for line in text.lines().map(str::trim) {
        if line == "DIRECT" {
            break;
        }
        match line.split_once(' ') {
            Some(("PROXY", address)) => {
                found.extend(crate::proxy::parse_proxy(address).map(|p| Proxy {
                    authorization: None,
                    ..p
                }));
            }
            Some(("SOCKS", address)) => tracing::warn!(
                %address,
                "the PAC file names a SOCKS proxy, which the agent doesn't use: skipped"
            ),
            _ => {}
        }
    }
    found
}

/// Runs `command` with `input` on its stdin and returns its stdout if it
/// exits successfully within `timeout` having written at most `limit`
/// bytes. Killed otherwise.
pub(crate) fn run(
    mut command: Command,
    input: &[u8],
    limit: usize,
    timeout: Duration,
) -> Result<Vec<u8>, String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("couldn't start {program}: {e}"))?;
    let (stdin, stdout, stderr) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    let input = input.to_vec();
    let writer = std::thread::spawn(move || {
        if let Some(mut stdin) = stdin {
            // A child that stops reading (or is killed) just ends this.
            let _ = stdin.write_all(&input);
        }
    });
    let over = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let reader = std::thread::spawn({
        let over = over.clone();
        move || {
            let mut out = Vec::new();
            if let Some(stdout) = stdout {
                let _ = stdout.take(limit as u64 + 1).read_to_end(&mut out);
            }
            if out.len() > limit {
                over.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            out
        }
    });
    let errors = std::thread::spawn(move || {
        let mut out = Vec::new();
        if let Some(stderr) = stderr {
            let _ = stderr.take(4096).read_to_end(&mut out);
        }
        out
    });
    let deadline = Instant::now() + timeout;
    let outcome = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) => {}
            Err(e) => break Err(format!("{program}: {e}")),
        }
        if Instant::now() >= deadline {
            break Err(format!("{program} took over {}s", timeout.as_secs()));
        }
        // Over the limit: no need to wait for the deadline.
        if over.load(std::sync::atomic::Ordering::Relaxed) {
            break Err(format!("{program} wrote over {limit} bytes"));
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let status = match outcome {
        Ok(status) => status,
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait();
            // Not joined: a grandchild may still hold the pipes open. The
            // threads end when it closes them.
            return Err(e);
        }
    };
    let _ = writer.join();
    let out = reader.join().unwrap_or_default();
    let errors = errors.join().unwrap_or_default();
    if out.len() > limit {
        return Err(format!("{program} wrote over {limit} bytes"));
    }
    if !status.success() {
        let message = String::from_utf8_lossy(&errors);
        let message = message.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
        return Err(format!("{program} failed ({status}): {}", message.trim()));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufRead as _;
    use std::net::TcpListener;

    fn sh(script: &str) -> Command {
        let mut c = Command::new("/bin/sh");
        c.args(["-c", script]);
        c
    }

    #[test]
    fn a_child_is_bounded_in_time_and_output() {
        let second = Duration::from_secs(1);
        assert_eq!(run(sh("cat"), b"hello", 100, second).unwrap(), b"hello");
        let started = Instant::now();
        let slow = run(sh("sleep 30; true"), &[], 100, second).unwrap_err();
        assert!(slow.contains("took over"), "{slow}");
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "killed, not waited for"
        );
        let chatty = run(sh("yes"), &[], 1000, Duration::from_secs(10)).unwrap_err();
        assert!(chatty.contains("over 1000 bytes"), "{chatty}");
        let failed = run(sh("echo nope >&2; exit 3"), &[], 100, second).unwrap_err();
        assert!(failed.contains("nope"), "{failed}");
        assert!(run(Command::new("/no/such/program"), &[], 1, second).is_err());
    }

    #[test]
    fn answers_are_read_up_to_direct() {
        let found = answer(
            "PROXY proxy.corp:3128\nSOCKS socks:1080\nPROXY [fd00::1]:8080\nDIRECT\nPROXY after:1\n",
        );
        let addresses: Vec<_> = found.iter().map(|p| p.address.as_str()).collect();
        assert_eq!(addresses, ["proxy.corp:3128", "[fd00::1]:8080"]);
        assert!(found.iter().all(|p| p.system && p.authorization.is_none()));
        assert_eq!(answer("DIRECT\nPROXY p:1\n"), Vec::new());
        assert_eq!(answer(""), Vec::new());
        assert_eq!(answer("PROXY not a proxy/\n"), Vec::new());
    }

    /// Serves `body` once for each of `n` connections, after `delay`.
    fn serve(body: Vec<u8>, delay: Duration) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming().take(2) {
                let Ok(mut stream) = stream else { return };
                let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                while reader.read_line(&mut line).is_ok_and(|n| n > 2) {
                    line.clear();
                }
                std::thread::sleep(delay);
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/x-ns-proxy-autoconfig\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&body);
            }
        });
        format!("http://{address}/wpad.dat")
    }

    #[test]
    fn pac_files_are_fetched_within_limits() {
        if !std::path::Path::new("/usr/bin/curl").exists() {
            eprintln!("no /usr/bin/curl here: skipped");
            return;
        }
        let script = "function FindProxyForURL(url, host) { return \"PROXY p:1\"; }";
        let url = serve(script.into(), Duration::ZERO);
        assert_eq!(fetch(&url, MAX_SCRIPT, FETCH_TIMEOUT).unwrap(), script);

        let big = serve(vec![b'x'; 10_000], Duration::ZERO);
        let e = fetch(&big, 1000, FETCH_TIMEOUT).unwrap_err();
        assert!(e.contains("couldn't fetch"), "{e}");

        let slow = serve(script.into(), Duration::from_secs(10));
        let started = Instant::now();
        assert!(fetch(&slow, MAX_SCRIPT, Duration::from_secs(1)).is_err());
        assert!(started.elapsed() < Duration::from_secs(5));

        assert!(fetch("file:///etc/passwd", MAX_SCRIPT, FETCH_TIMEOUT).is_err());
        assert!(fetch("ftp://wpad/wpad.dat", MAX_SCRIPT, FETCH_TIMEOUT).is_err());
    }
}
