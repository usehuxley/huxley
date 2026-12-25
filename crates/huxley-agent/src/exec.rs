//! The exec process (design §6.10.4.5): runs scripts the core has already
//! verified.
//!
//! The core has no network, and anything it starts would inherit that, so
//! scripts run here instead: a root (SYSTEM) process with the device's
//! normal network and **no keys**. It takes runs only from the core's exec
//! socket, which only root (SYSTEM) can open and the network process never
//! can, and it trusts the core's checks: it never sees a task it could
//! verify, only the core's verdict.
//!
//! Each run gets a fresh working directory that only root can enter. The
//! source is hashed again just before it runs. Parameters arrive as a JSON
//! file (`HUXLEY_PARAMETERS`), never substituted into the source; secrets
//! in a file of their own (`HUXLEY_SECRETS`), overwritten afterwards and
//! scrubbed from the output. A timeout kills the whole process tree, and
//! output is capped.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use tokio::io::AsyncReadExt as _;
use tokio_util::sync::CancellationToken;

use crate::ipc::{self, ExecRequest, ExecResponse, RunJob, RunOutcome};

/// After the script exits, how long its output may take to drain (a
/// background process it left holding the pipes is killed after this).
const DRAIN: Duration = Duration::from_secs(2);

fn failed(reason: impl Into<String>) -> RunOutcome {
    RunOutcome {
        status: "failed".into(),
        exit_code: None,
        stdout: String::new(),
        stderr: String::new(),
        truncated: false,
        reason: reason.into(),
    }
}

/// The interpreter and its arguments for a language.
fn interpreter(language: &str, script: &Path) -> Option<(&'static str, Vec<String>)> {
    let script = script.display().to_string();
    match language {
        "pwsh" => Some((
            if cfg!(windows) { "pwsh.exe" } else { "pwsh" },
            vec![
                "-NoProfile".into(),
                "-NonInteractive".into(),
                "-File".into(),
                script,
            ],
        )),
        "python" => Some((
            if cfg!(windows) {
                "python.exe"
            } else {
                "python3"
            },
            vec![script],
        )),
        _ => None,
    }
}

/// A clean environment: what the platform needs, and the run's own paths.
fn base_env(dir: &Path) -> Vec<(String, String)> {
    let dir = dir.display().to_string();
    if cfg!(windows) {
        let mut env: Vec<(String, String)> = [
            "SystemRoot",
            "windir",
            "SystemDrive",
            "ProgramData",
            "ProgramFiles",
            "ProgramFiles(x86)",
            "CommonProgramFiles",
            "PATHEXT",
            "COMSPEC",
            "PATH",
        ]
        .iter()
        .filter_map(|k| std::env::var(k).ok().map(|v| ((*k).to_owned(), v)))
        .collect();
        env.push(("TEMP".into(), dir.clone()));
        env.push(("TMP".into(), dir));
        env
    } else {
        vec![
            (
                "PATH".into(),
                "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin".into(),
            ),
            ("LANG".into(), "C.UTF-8".into()),
            ("HOME".into(), dir.clone()),
            ("TMPDIR".into(), dir),
        ]
    }
}

/// Reads a stream to the end, keeping at most `cap` bytes.
async fn capture(mut stream: impl tokio::io::AsyncRead + Unpin, cap: usize) -> (Vec<u8>, bool) {
    let mut kept = Vec::new();
    let mut cut = false;
    let mut buf = [0u8; 8192];
    loop {
        match stream.read(&mut buf).await {
            Ok(0) | Err(_) => return (kept, cut),
            Ok(n) => {
                let room = cap.saturating_sub(kept.len());
                kept.extend_from_slice(&buf[..n.min(room)]);
                cut |= n > room;
            }
        }
    }
}

/// The secret values in a run's secrets JSON (strings of 4 or more
/// characters), to scrub from what the script printed.
fn secret_values(secrets: Option<&str>) -> Vec<String> {
    fn walk(v: &serde_json::Value, out: &mut Vec<String>) {
        match v {
            serde_json::Value::String(s) if s.chars().count() >= 4 => out.push(s.clone()),
            serde_json::Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
            serde_json::Value::Object(o) => o.values().for_each(|x| walk(x, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    if let Some(v) = secrets.and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok()) {
        walk(&v, &mut out);
    }
    // Longest first, so a secret containing another is replaced whole.
    out.sort_by_key(|s| std::cmp::Reverse(s.len()));
    out
}

fn scrub(text: &str, secrets: &[String]) -> String {
    secrets.iter().fold(text.to_owned(), |acc, s| {
        acc.replace(s.as_str(), "[secret]")
    })
}

/// Kills the run's whole process tree.
fn kill_tree(pid: u32) {
    #[cfg(unix)]
    {
        if let Some(pid) = i32::try_from(pid)
            .ok()
            .and_then(rustix::process::Pid::from_raw)
        {
            let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
        }
    }
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("taskkill")
            .args(["/T", "/F", "/PID", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

#[cfg(unix)]
fn private_dir(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::create_dir_all(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
}

#[cfg(not(unix))]
fn private_dir(dir: &Path) -> std::io::Result<()> {
    // Under ProgramData\Huxley\Agent, whose ACL admits only SYSTEM and
    // administrators (set by the installer).
    std::fs::create_dir_all(dir)
}

fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::write(path, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// Overwrites the secrets file, then removes the run's directory.
fn wipe(dir: &Path) {
    let secrets = dir.join("secrets.json");
    if let Ok(meta) = std::fs::metadata(&secrets) {
        let _ = std::fs::write(
            &secrets,
            vec![0u8; usize::try_from(meta.len()).unwrap_or(0)],
        );
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// Runs one verified job in a fresh directory under `work_root`.
pub async fn execute(job: &RunJob, work_root: &Path) -> RunOutcome {
    let dir = work_root.join(job.task_id.to_string());
    let outcome = execute_in(job, &dir).await;
    wipe(&dir);
    outcome
}

#[allow(clippy::too_many_lines)] // one run, start to finish
async fn execute_in(job: &RunJob, dir: &Path) -> RunOutcome {
    if job.run_as != "system" {
        return failed(format!("running as {:?} isn't supported yet", job.run_as));
    }
    let file = match job.language.as_str() {
        "pwsh" => "main.ps1",
        "python" => "main.py",
        other => return failed(format!("{other} scripts aren't supported")),
    };
    if let Err(e) = private_dir(dir) {
        return failed(format!("couldn't make the run's directory: {e}"));
    }
    let script = dir.join(file);
    let parameters = dir.join("parameters.json");
    let secrets = dir.join("secrets.json");
    let written = write_private(&script, job.source.as_bytes())
        .and_then(|()| {
            write_private(
                &parameters,
                &serde_json::to_vec(&job.parameters).unwrap_or_default(),
            )
        })
        .and_then(|()| match &job.secrets {
            Some(s) => write_private(&secrets, s.as_bytes()),
            None => Ok(()),
        });
    if let Err(e) = written {
        return failed(format!("couldn't write the run's files: {e}"));
    }
    // The approved source, still, just before it runs.
    let on_disk = std::fs::read(&script).unwrap_or_default();
    if URL_SAFE_NO_PAD.encode(huxley_agent_crypto::sha384(&[&on_disk])) != job.source_sha384 {
        return failed("the script changed on disk before it could run");
    }
    let Some((program, args)) = interpreter(&job.language, &script) else {
        return failed("no interpreter");
    };
    let mut command = tokio::process::Command::new(program);
    command
        .args(&args)
        .current_dir(dir)
        .env_clear()
        .envs(base_env(dir))
        .env("HUXLEY_TASK_ID", job.task_id.to_string())
        .env("HUXLEY_PARAMETERS", &parameters)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if job.secrets.is_some() {
        command.env("HUXLEY_SECRETS", &secrets);
    }
    #[cfg(unix)]
    command.process_group(0);
    let mut child = match command.spawn() {
        Ok(c) => c,
        Err(e) => return failed(format!("couldn't start {program}: {e}")),
    };
    let pid = child.id().unwrap_or(0);
    let cap = usize::try_from(job.output_bytes / 2).unwrap_or(usize::MAX);
    let stdout = tokio::spawn(capture(child.stdout.take().expect("piped"), cap));
    let stderr = tokio::spawn(capture(child.stderr.take().expect("piped"), cap));
    let waited = tokio::time::timeout(
        Duration::from_secs(u64::from(job.timeout_secs)),
        child.wait(),
    )
    .await;
    let (status, exit_code, reason) = match waited {
        Ok(Ok(exit)) => {
            let code = exit.code();
            if exit.success() {
                ("succeeded", code, String::new())
            } else if code.is_some() {
                ("failed", code, String::new())
            } else {
                ("failed", None, "stopped by a signal".to_owned())
            }
        }
        Ok(Err(e)) => ("failed", None, format!("couldn't wait for the script: {e}")),
        Err(_) => {
            kill_tree(pid);
            let _ = child.wait().await;
            (
                "timed_out",
                None,
                format!("stopped after {} seconds", job.timeout_secs),
            )
        }
    };
    // Output drains when the pipes close; anything the script left behind
    // holding them is killed.
    let drained = tokio::time::timeout(DRAIN, async {
        (
            stdout.await.unwrap_or_default(),
            stderr.await.unwrap_or_default(),
        )
    })
    .await;
    let ((out, cut_out), (err, cut_err)) = if let Ok(both) = drained {
        both
    } else {
        kill_tree(pid);
        ((Vec::new(), true), (Vec::new(), true))
    };
    let hidden = secret_values(job.secrets.as_deref());
    RunOutcome {
        status: status.into(),
        exit_code,
        stdout: scrub(&String::from_utf8_lossy(&out), &hidden),
        stderr: scrub(&String::from_utf8_lossy(&err), &hidden),
        truncated: cut_out || cut_err,
        reason,
    }
}

/// Starts the platform installer for a verified package, apart from this
/// process: the package restarts the agent's services, this one included.
fn start_installer(format: &str, package: &std::path::Path) -> Result<(), String> {
    let (program, args) = crate::update::installer(format, package)
        .ok_or_else(|| format!("no installer for {format} packages"))?;
    let mut command = std::process::Command::new(&program);
    command
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP: the MSI stops this
        // service while it upgrades the agent.
        command.creation_flags(0x0000_0008 | 0x0000_0200);
    }
    command
        .spawn()
        .map(drop)
        .map_err(|e| format!("couldn't start {program}: {e}"))
}

async fn call(
    stream: &mut crate::transport::Stream,
    request: &ExecRequest,
) -> anyhow::Result<ExecResponse> {
    ipc::write_frame(stream, request).await?;
    Ok(ipc::read_frame(stream).await?)
}

/// Takes runs from the core's exec socket and runs them, one at a time,
/// until stopped.
pub async fn run(
    socket: PathBuf,
    work_root: PathBuf,
    stop: CancellationToken,
) -> anyhow::Result<()> {
    let mut backoff = Duration::from_millis(200);
    while !stop.is_cancelled() {
        let session = async {
            let mut stream = crate::transport::connect(&socket).await?;
            // A squatter on the exec pipe would choose what runs as SYSTEM.
            crate::transport::check_server_is_core(&stream)?;
            loop {
                let job = match call(&mut stream, &ExecRequest::NextRun).await? {
                    ExecResponse::Run { job } => job,
                    ExecResponse::Install {
                        path,
                        format,
                        version,
                    } => {
                        let error = start_installer(&format, &path).err();
                        if let Some(e) = &error {
                            tracing::error!(error = %e, %version, "couldn't start the update");
                        } else {
                            tracing::info!(%version, "started the update installer");
                        }
                        call(&mut stream, &ExecRequest::Installing { version, error }).await?;
                        continue;
                    }
                    ExecResponse::Idle => continue,
                    ExecResponse::Error { message } => anyhow::bail!("the core: {message}"),
                    ExecResponse::Ok => anyhow::bail!("unexpected answer"),
                };
                let task_id = job.task_id;
                call(&mut stream, &ExecRequest::Started { task_id }).await?;
                tracing::info!(%task_id, language = job.language, "running");
                let outcome = execute(&job, &work_root).await;
                tracing::info!(%task_id, status = outcome.status, exit_code = ?outcome.exit_code, "finished");
                call(&mut stream, &ExecRequest::Finished { task_id, outcome }).await?;
            }
            #[allow(unreachable_code)]
            Ok::<(), anyhow::Error>(())
        };
        tokio::select! {
            () = stop.cancelled() => return Ok(()),
            result = session => {
                if let Err(e) = result {
                    tracing::warn!(error = %e, "exec: lost the core; retrying");
                }
            }
        }
        tokio::select! {
            () = stop.cancelled() => return Ok(()),
            () = tokio::time::sleep(backoff) => {}
        }
        backoff = (backoff * 2).min(Duration::from_secs(10));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(source: &str, secrets: Option<&str>, timeout_secs: u32, output_bytes: u32) -> RunJob {
        RunJob {
            task_id: uuid::Uuid::now_v7(),
            language: "python".into(),
            source: source.into(),
            source_sha384: URL_SAFE_NO_PAD
                .encode(huxley_agent_crypto::sha384(&[source.as_bytes()])),
            parameters: serde_json::json!({ "Name": "world" }),
            secrets: secrets.map(str::to_owned),
            timeout_secs,
            output_bytes,
            run_as: "system".into(),
        }
    }

    fn has_python() -> bool {
        std::process::Command::new("python3")
            .arg("-c")
            .arg("pass")
            .status()
            .is_ok_and(|s| s.success())
    }

    #[tokio::test]
    async fn a_script_reads_its_parameters_and_its_directory_is_removed() {
        if !has_python() {
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let j = job(
            "import json, os\np = json.load(open(os.environ['HUXLEY_PARAMETERS']))\nprint('hello', p['Name'])\nprint('cwd', os.path.realpath(os.getcwd()) == os.path.realpath(os.path.dirname(os.environ['HUXLEY_PARAMETERS'])))",
            None,
            30,
            65_536,
        );
        let out = execute(&j, root.path()).await;
        assert_eq!(out.status, "succeeded", "{out:?}");
        assert_eq!(out.exit_code, Some(0));
        assert!(
            out.stdout.contains("hello world") && out.stdout.contains("cwd True"),
            "{out:?}"
        );
        assert!(!root.path().join(j.task_id.to_string()).exists());
    }

    #[tokio::test]
    async fn failures_timeouts_and_swapped_sources() {
        if !has_python() {
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let out = execute(&job("import sys; sys.exit(3)", None, 30, 1024), root.path()).await;
        assert_eq!((out.status.as_str(), out.exit_code), ("failed", Some(3)));
        // The whole tree goes on a timeout, children included.
        let started = std::time::Instant::now();
        let out = execute(
            &job(
                "import subprocess, time\nsubprocess.Popen(['sleep', '60'])\ntime.sleep(60)",
                None,
                1,
                1024,
            ),
            root.path(),
        )
        .await;
        assert_eq!(out.status, "timed_out", "{out:?}");
        assert!(started.elapsed() < Duration::from_secs(10));
        // A source that doesn't match the approved hash never runs.
        let mut swapped = job("print('approved')", None, 30, 1024);
        swapped.source = "print('swapped')".into();
        let out = execute(&swapped, root.path()).await;
        assert_eq!(out.status, "failed");
        assert!(out.reason.contains("changed"), "{out:?}");
        // Unsupported accounts and languages are refused.
        let mut user = job("print(1)", None, 30, 1024);
        user.run_as = "user".into();
        assert_eq!(execute(&user, root.path()).await.status, "failed");
    }

    #[tokio::test]
    async fn output_is_capped_and_secrets_are_scrubbed_and_wiped() {
        if !has_python() {
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let out = execute(&job("print('x' * 100000)", None, 30, 1000), root.path()).await;
        assert!(out.truncated);
        assert!(out.stdout.len() <= 500);
        let j = job(
            "import json, os\ns = json.load(open(os.environ['HUXLEY_SECRETS']))\nprint('the password is', s['password'])",
            Some(r#"{"password":"hunter2-very-secret"}"#),
            30,
            65_536,
        );
        let out = execute(&j, root.path()).await;
        assert_eq!(out.status, "succeeded", "{out:?}");
        assert!(out.stdout.contains("the password is [secret]"), "{out:?}");
        assert!(!out.stdout.contains("hunter2"));
        assert!(!root.path().join(j.task_id.to_string()).exists());
    }
}
