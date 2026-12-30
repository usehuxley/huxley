//! The core has no network (§6.10.4.2). On Linux it's enforced inside the
//! process, so it holds on any init system: seccomp refuses creating IP or
//! packet sockets (and `io_uring`, which could sidestep it), and Landlock,
//! where the kernel has network rules (6.7+), refuses TCP connect and bind
//! as well. systemd's `IPAddressDeny=any` in the unit is a third layer.
//! Landlock covers only the thread that applies it and the threads that
//! thread starts later, so the core applies it ([`forbid_tcp`]) before its
//! runtime starts any worker; seccomp covers every thread whenever it's
//! applied ([`forbid_network`], once the core's sockets are open).
//! On macOS, launchd starts the core under a sandbox profile that refuses
//! IP traffic (`packaging/macos`): setting one from inside the process
//! needs FFI the workspace forbids. Windows (a firewall rule for the
//! service SID) comes with its build.

/// Landlock's network rules (no TCP connect or bind), for this thread and
/// every thread it starts from now on: call it before the async runtime
/// starts. Whether the kernel enforces them (6.7+) is logged and returned.
#[cfg(target_os = "linux")]
pub fn forbid_tcp() -> bool {
    landlock_network()
}

#[cfg(not(target_os = "linux"))]
pub fn forbid_tcp() -> bool {
    false
}

/// Applies the seccomp filter to every thread of the process, now and
/// later. (Landlock's rules are [`forbid_tcp`]'s, applied earlier.)
#[cfg(target_os = "linux")]
pub fn forbid_network() -> anyhow::Result<()> {
    use std::collections::BTreeMap;

    use seccompiler::{
        BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompFilter,
        SeccompRule,
    };

    let arch = std::env::consts::ARCH
        .try_into()
        .map_err(|_| anyhow::anyhow!("seccomp doesn't support {}", std::env::consts::ARCH))?;
    let domain = |family: i32| {
        SeccompRule::new(vec![SeccompCondition::new(
            0,
            SeccompCmpArgLen::Dword,
            SeccompCmpOp::Eq,
            u64::try_from(family).unwrap_or(0),
        )?])
    };
    let mut rules: BTreeMap<i64, Vec<SeccompRule>> = BTreeMap::new();
    rules.insert(
        libc::SYS_socket,
        vec![
            domain(libc::AF_INET)?,
            domain(libc::AF_INET6)?,
            domain(libc::AF_PACKET)?,
        ],
    );
    rules.insert(libc::SYS_io_uring_setup, vec![]);
    let filter = SeccompFilter::new(
        rules,
        SeccompAction::Allow,
        SeccompAction::Errno(u32::try_from(libc::EACCES).unwrap_or(13)),
        arch,
    )?;
    let program: BpfProgram = filter.try_into()?;
    seccompiler::apply_filter_all_threads(&program)?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn landlock_network() -> bool {
    use landlock::{ABI, Access, AccessNet, Ruleset, RulesetAttr as _, RulesetStatus};
    let applied = Ruleset::default()
        .handle_access(AccessNet::from_all(ABI::V4))
        .and_then(landlock::Ruleset::create)
        .and_then(landlock::RulesetCreated::restrict_self);
    match applied {
        Ok(status) => {
            tracing::info!(?status.ruleset, "landlock network rules");
            status.ruleset != RulesetStatus::NotEnforced
        }
        Err(e) => {
            tracing::info!(error = %e, "landlock network rules unavailable (needs Linux 6.7+)");
            false
        }
    }
}

/// Confines the scan process (ADR-158): seccomp refuses sockets of any
/// family but IPv4, IPv6, netlink and Unix (so no packet sockets), along
/// with `io_uring` and running programs; Landlock refuses every file but
/// those under `/proc/net`. Call it on the thread that runs the scan,
/// before any other thread starts (Landlock covers the calling thread and
/// the threads it starts; seccomp covers every thread).
#[cfg(target_os = "linux")]
pub fn confine_scan() -> anyhow::Result<()> {
    seccompiler::apply_filter_all_threads(&scan_filter()?)?;
    landlock_files_proc_net();
    Ok(())
}

/// The scan process's seccomp filter: `socket()` of any family but these
/// four, `io_uring_setup`, `execve` and `execveat` fail with `EACCES`.
#[cfg(target_os = "linux")]
fn scan_filter() -> anyhow::Result<seccompiler::BpfProgram> {
    use std::collections::BTreeMap;

    use seccompiler::{
        SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompFilter, SeccompRule,
    };

    let arch = std::env::consts::ARCH
        .try_into()
        .map_err(|_| anyhow::anyhow!("seccomp doesn't support {}", std::env::consts::ARCH))?;
    let not = |family: i32| {
        SeccompCondition::new(
            0,
            SeccompCmpArgLen::Dword,
            SeccompCmpOp::Ne,
            u64::try_from(family).unwrap_or(0),
        )
    };
    let mut rules: BTreeMap<i64, Vec<SeccompRule>> = BTreeMap::new();
    // One rule, its conditions all true: a family that's none of these.
    rules.insert(
        libc::SYS_socket,
        vec![SeccompRule::new(vec![
            not(libc::AF_INET)?,
            not(libc::AF_INET6)?,
            not(libc::AF_NETLINK)?,
            not(libc::AF_UNIX)?,
        ])?],
    );
    rules.insert(libc::SYS_io_uring_setup, vec![]);
    rules.insert(libc::SYS_execve, vec![]);
    rules.insert(libc::SYS_execveat, vec![]);
    let filter = SeccompFilter::new(
        rules,
        SeccompAction::Allow,
        SeccompAction::Errno(u32::try_from(libc::EACCES).unwrap_or(13)),
        arch,
    )?;
    Ok(filter.try_into()?)
}

#[cfg(target_os = "linux")]
fn landlock_files_proc_net() {
    use landlock::{
        ABI, Access, AccessFs, PathBeneath, PathFd, Ruleset, RulesetAttr as _,
        RulesetCreatedAttr as _,
    };
    let abi = ABI::V5;
    let applied = Ruleset::default()
        .handle_access(AccessFs::from_all(abi))
        .and_then(Ruleset::create)
        .and_then(|r| match PathFd::new("/proc/net") {
            Ok(fd) => r.add_rule(PathBeneath::new(fd, AccessFs::from_read(abi))),
            Err(e) => {
                tracing::info!(error = %e, "can't open /proc/net: no files at all, then");
                Ok(r)
            }
        })
        .and_then(landlock::RulesetCreated::restrict_self);
    match applied {
        Ok(status) => tracing::info!(?status.ruleset, "landlock file rules"),
        Err(e) => tracing::info!(error = %e, "landlock file rules unavailable"),
    }
}

#[cfg(not(target_os = "linux"))]
pub fn confine_scan() -> anyhow::Result<()> {
    tracing::info!("the scan process's confinement is its own account here");
    Ok(())
}

#[cfg(target_os = "macos")]
pub fn forbid_network() -> anyhow::Result<()> {
    tracing::info!("network isolation comes from the launchd sandbox profile");
    Ok(())
}

#[cfg(windows)]
pub fn forbid_network() -> anyhow::Result<()> {
    tracing::info!("network isolation comes from the firewall rule for the core's service SID");
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub fn forbid_network() -> anyhow::Result<()> {
    tracing::warn!("the core's network isolation isn't implemented on this platform yet");
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    #[test]
    fn after_forbidding_ip_sockets_fail_but_unix_sockets_work() {
        // In a thread of its own: the filter also covers threads created
        // later, so use a fresh process-like thread and only check here.
        std::thread::spawn(|| {
            // Apply to this thread only, so the rest of the test binary is
            // unaffected.
            use std::collections::BTreeMap;

            use seccompiler::{
                BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition,
                SeccompFilter, SeccompRule,
            };
            let domain = |family: i32| {
                SeccompRule::new(vec![
                    SeccompCondition::new(
                        0,
                        SeccompCmpArgLen::Dword,
                        SeccompCmpOp::Eq,
                        u64::try_from(family).unwrap(),
                    )
                    .unwrap(),
                ])
                .unwrap()
            };
            let mut rules: BTreeMap<i64, Vec<SeccompRule>> = BTreeMap::new();
            rules.insert(
                libc::SYS_socket,
                vec![domain(libc::AF_INET), domain(libc::AF_INET6)],
            );
            let filter = SeccompFilter::new(
                rules,
                SeccompAction::Allow,
                SeccompAction::Errno(u32::try_from(libc::EACCES).unwrap()),
                std::env::consts::ARCH.try_into().unwrap(),
            )
            .unwrap();
            let program: BpfProgram = filter.try_into().unwrap();
            seccompiler::apply_filter(&program).unwrap();
            assert!(std::net::TcpStream::connect("127.0.0.1:9").is_err());
            assert!(std::net::UdpSocket::bind("127.0.0.1:0").is_err());
            assert!(std::os::unix::net::UnixStream::pair().is_ok());
        })
        .join()
        .unwrap();
    }

    /// Landlock's rules, applied before a runtime starts, cover the
    /// runtime's worker threads (sc-379: the core used to apply them after
    /// its runtime had started). Skipped where the kernel has no Landlock
    /// network rules.
    #[test]
    fn tcp_is_refused_on_threads_started_after_forbid_tcp() {
        std::thread::spawn(|| {
            if !super::forbid_tcp() {
                eprintln!("skipped: no Landlock network rules here");
                return;
            }
            assert!(std::net::TcpListener::bind("127.0.0.1:0").is_err());
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .unwrap();
            let on_worker = runtime.block_on(async {
                tokio::spawn(async {
                    (
                        tokio::net::TcpListener::bind("127.0.0.1:0").await.is_err(),
                        tokio::net::TcpStream::connect("127.0.0.1:9").await.is_err(),
                        std::os::unix::net::UnixStream::pair().is_ok(),
                    )
                })
                .await
                .unwrap()
            });
            assert_eq!(on_worker, (true, true, true));
        })
        .join()
        .unwrap();
        // The test binary's other threads are untouched.
        assert!(std::net::TcpListener::bind("127.0.0.1:0").is_ok());
    }

    /// The scan process's filter (ADR-158), on one thread: IP, netlink and
    /// Unix sockets work; packet sockets and running programs don't.
    #[test]
    fn the_scan_filter_allows_only_its_socket_families() {
        let program = super::scan_filter().unwrap();
        std::thread::spawn(move || {
            seccompiler::apply_filter(&program).unwrap();
            assert!(std::net::UdpSocket::bind("127.0.0.1:0").is_ok());
            assert!(std::os::unix::net::UnixStream::pair().is_ok());
            assert!(
                socket2::Socket::new(
                    socket2::Domain::from(libc::AF_NETLINK),
                    socket2::Type::RAW,
                    Some(socket2::Protocol::from(libc::NETLINK_ROUTE)),
                )
                .is_ok()
            );
            let packet = socket2::Socket::new(
                socket2::Domain::from(libc::AF_PACKET),
                socket2::Type::DGRAM,
                None,
            )
            .unwrap_err();
            assert_eq!(packet.raw_os_error(), Some(libc::EACCES));
            let exec = std::process::Command::new("/bin/true")
                .status()
                .unwrap_err();
            assert_eq!(exec.raw_os_error(), Some(libc::EACCES));
        })
        .join()
        .unwrap();
    }

    /// HTTPS page titles (sc-409) work in the scan process's sandbox:
    /// rustls reads no files (no root store) and opens IP sockets only.
    #[test]
    fn https_titles_work_in_the_scan_sandbox() {
        let port = crate::scan::probe::tests::server(Some(rustls::ALL_VERSIONS), |_| {
            "HTTP/1.1 200 OK\r\n\r\n<title>Sandboxed</title>".to_owned()
        });
        let program = super::scan_filter().unwrap();
        let title = std::thread::spawn(move || {
            seccompiler::apply_filter(&program).unwrap();
            super::landlock_files_proc_net();
            // Files are refused here now, where Landlock is enforced.
            let files_refused = std::fs::read("/etc/hostname").is_err();
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            let title = runtime.block_on(async {
                use crate::scan::probe;
                let ip = "127.0.0.1".parse().unwrap();
                let (_, stream) = probe::tcp(ip, port).await;
                let limiter = crate::scan::rate::Limiter::new(
                    100,
                    Box::new(crate::scan::rate::SystemClock::default()),
                );
                probe::Web::new(probe::Scope::default())
                    .page(stream.unwrap(), probe::Scheme::Https, ip, port, &limiter)
                    .await
                    .and_then(|p| p.title)
            });
            if !files_refused {
                eprintln!("no Landlock file rules here: only seccomp was checked");
            }
            title
        })
        .join()
        .unwrap();
        assert_eq!(title.as_deref(), Some("Sandboxed"));
    }
}
