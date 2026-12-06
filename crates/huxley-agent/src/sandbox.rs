//! The core has no network (§6.10.4.2). On Linux it's enforced inside the
//! process, so it holds on any init system: seccomp refuses creating IP or
//! packet sockets (and `io_uring`, which could sidestep it), and Landlock,
//! where the kernel has network rules (6.7+), refuses TCP connect and bind
//! as well. systemd's `IPAddressDeny=any` in the unit is a third layer.
//! On macOS, launchd starts the core under a sandbox profile that refuses
//! IP traffic (`packaging/macos`): setting one from inside the process
//! needs FFI the workspace forbids. Windows (a firewall rule for the
//! service SID) comes with its build.

/// Applies the restrictions to every thread of the process, now and later.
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
    landlock_network();
    Ok(())
}

#[cfg(target_os = "linux")]
fn landlock_network() {
    use landlock::{ABI, Access, AccessNet, Ruleset, RulesetAttr as _};
    let applied = Ruleset::default()
        .handle_access(AccessNet::from_all(ABI::V4))
        .and_then(landlock::Ruleset::create)
        .and_then(landlock::RulesetCreated::restrict_self);
    match applied {
        Ok(status) => tracing::info!(?status.ruleset, "landlock network rules"),
        Err(e) => {
            tracing::info!(error = %e, "landlock network rules unavailable (needs Linux 6.7+)");
        }
    }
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
}
