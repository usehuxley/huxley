//! The local channel between the core and the network process
//! (§6.10.4.2), per platform:
//!
//! - **Unix:** a socket (0660, the network process's group), and the peer's
//!   uid checked on every connection.
//! - **Windows:** a named pipe whose access list admits only SYSTEM (the
//!   core) and the network service's own SID, and refuses network logons,
//!   so nothing else on the machine (or off it) can open it. The clients
//!   also check who the server is, against pipe squatting: the network and
//!   exec processes that the core's pipes are the core's (sc-300), the
//!   relay process that the relay pipe is the network service's (sc-288),
//!   the scan process that the results pipe is (ADR-158).
//!   See [`check_server_is_core`].

use std::path::Path;

/// The Windows service names (and so their service SIDs).
pub const CORE_SERVICE: &str = "HuxleyAgentCore";
pub const NET_SERVICE: &str = "HuxleyAgentNet";
pub const EXEC_SERVICE: &str = "HuxleyAgentExec";
pub const RELAY_SERVICE: &str = "HuxleyAgentRelay";
pub const SCAN_SERVICE: &str = "HuxleyAgentScan";

/// A service's SID (`NT SERVICE\<name>`): S-1-5-80 followed by the SHA-1
/// of the upper-cased name in UTF-16LE, as five little-endian integers.
/// Deterministic, so the pipe's access list can name the network service
/// before it has ever run.
pub fn service_sid(name: &str) -> String {
    let utf16: Vec<u8> = name
        .to_uppercase()
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let digest = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA1_FOR_LEGACY_USE_ONLY, &utf16);
    let parts: Vec<String> = digest
        .as_ref()
        .chunks(4)
        .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]).to_string())
        .collect();
    format!("S-1-5-80-{}", parts.join("-"))
}

/// The exec pipe's: SYSTEM only (the core and the exec process), network
/// logons refused. The network service can't open it.
pub const EXEC_PIPE_SDDL: &str = "D:P(D;;GA;;;NU)(A;;GA;;;SY)";

/// The pipe's security descriptor: protected DACL, full access for
/// SYSTEM, read/write for the network service, network logons refused.
pub fn pipe_sddl(net_service_sid: &str) -> String {
    format!("D:P(D;;GA;;;NU)(A;;GA;;;SY)(A;;GRGW;;;{net_service_sid})")
}

/// The relay pipe's (sc-251), which the network process creates: SYSTEM
/// and the network service in full, read/write for the relay service,
/// network logons refused. The relay service can't open the core's pipe.
pub fn relay_pipe_sddl(net_service_sid: &str, relay_service_sid: &str) -> String {
    format!("D:P(D;;GA;;;NU)(A;;GA;;;SY)(A;;GA;;;{net_service_sid})(A;;GRGW;;;{relay_service_sid})")
}

/// The core's scan pipe (ADR-158): SYSTEM in full, read/write for the
/// scan service, network logons refused. Not the network service's.
pub fn scan_pipe_sddl(scan_service_sid: &str) -> String {
    format!("D:P(D;;GA;;;NU)(A;;GA;;;SY)(A;;GRGW;;;{scan_service_sid})")
}

/// The results pipe, which the network process creates: SYSTEM and the
/// network service in full, read/write for the scan service, network
/// logons refused.
pub fn results_pipe_sddl(net_service_sid: &str, scan_service_sid: &str) -> String {
    format!("D:P(D;;GA;;;NU)(A;;GA;;;SY)(A;;GA;;;{net_service_sid})(A;;GRGW;;;{scan_service_sid})")
}

#[cfg(unix)]
mod imp {
    use super::Path;
    use tokio::net::{UnixListener, UnixStream};

    pub type Stream = UnixStream;
    pub type BlockingStream = std::os::unix::net::UnixStream;

    #[derive(Debug)]
    pub struct Listener {
        inner: UnixListener,
        /// The one other uid allowed (the network process's, or for the
        /// relay socket the relay process's); our own is always allowed.
        peer_uid: Option<u32>,
    }

    /// Binds the core's socket: the directory 0750 and the socket 0660,
    /// both in the network process's group when it's known (run
    /// directories are often cleared at boot, so the core sets this up
    /// itself rather than relying on the installer).
    #[allow(clippy::similar_names)] // uid and gid
    pub fn bind(
        path: &Path,
        net_uid: Option<u32>,
        net_gid: Option<u32>,
    ) -> std::io::Result<Listener> {
        use std::os::unix::fs::PermissionsExt as _;
        let group = |p: &Path| -> std::io::Result<()> {
            if let Some(gid) = net_gid {
                // Only the root core can change the group; as anyone else
                // (tests, development) the default group is fine.
                if rustix::process::geteuid().is_root() {
                    rustix::fs::chown(p, None, Some(rustix::fs::Gid::from_raw(gid)))?;
                }
            }
            Ok(())
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o750))?;
            group(dir)?;
        }
        let _ = std::fs::remove_file(path);
        let inner = UnixListener::bind(path)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o660))?;
        group(path)?;
        Ok(Listener {
            inner,
            peer_uid: net_uid,
        })
    }

    /// Binds the exec socket: 0600, owned by the core's user (root), and
    /// only that uid may connect: the network process never can.
    pub fn bind_exec(path: &Path) -> std::io::Result<Listener> {
        use std::os::unix::fs::PermissionsExt as _;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let _ = std::fs::remove_file(path);
        let inner = UnixListener::bind(path)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        Ok(Listener {
            inner,
            peer_uid: None,
        })
    }

    /// Binds the network process's relay socket (sc-251): 0666 in a
    /// directory others can reach, since the relay process has an account
    /// of its own, but only `relay_uid` (and our own uid) may talk on it.
    pub fn bind_relay(path: &Path, relay_uid: Option<u32>) -> std::io::Result<Listener> {
        use std::os::unix::fs::PermissionsExt as _;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let _ = std::fs::remove_file(path);
        let inner = UnixListener::bind(path)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o666))?;
        Ok(Listener {
            inner,
            peer_uid: relay_uid,
        })
    }

    /// Binds the core's scan socket (ADR-158): 0600 and owned by the scan
    /// process's user, so only it (and root) can connect, and only `scan_uid`
    /// (and our own uid) may talk on it. The directory, the core's, becomes
    /// 0751 so the scan process can reach the socket: every socket in it
    /// has its own permissions and peer check.
    pub fn bind_scan(path: &Path, scan_uid: Option<u32>) -> std::io::Result<Listener> {
        use std::os::unix::fs::PermissionsExt as _;
        let root = rustix::process::geteuid().is_root();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
            if root {
                std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o751))?;
            }
        }
        let _ = std::fs::remove_file(path);
        let inner = UnixListener::bind(path)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        if root && let Some(uid) = scan_uid {
            rustix::fs::chown(path, Some(rustix::fs::Uid::from_raw(uid)), None)?;
        }
        Ok(Listener {
            inner,
            peer_uid: scan_uid,
        })
    }

    /// Binds the network process's results socket (ADR-158), as the relay
    /// socket: 0666 in a directory the scan process can reach, but only
    /// `scan_uid` (and our own uid) may talk on it.
    pub fn bind_scan_results(path: &Path, scan_uid: Option<u32>) -> std::io::Result<Listener> {
        bind_relay(path, scan_uid)
    }

    /// For the scan process, whether the results socket is the network
    /// process's: its peer runs as `net_uid` or as us (tests, development).
    pub fn check_server_is_net(stream: &Stream, net_uid: Option<u32>) -> std::io::Result<()> {
        let me = rustix::process::geteuid().as_raw();
        match stream.peer_cred() {
            Ok(cred) if cred.uid() == me || net_uid.is_some_and(|u| cred.uid() == u) => Ok(()),
            Ok(cred) => Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!(
                    "the results socket is served by uid {}, not the network process's: not using it",
                    cred.uid()
                ),
            )),
            Err(e) => Err(e),
        }
    }

    /// Whether the process at the other end of `stream` runs as us or as
    /// `uid`.
    pub fn peer_is(stream: &Stream, uid: Option<u32>) -> bool {
        let me = rustix::process::geteuid().as_raw();
        stream
            .peer_cred()
            .is_ok_and(|cred| cred.uid() == me || uid.is_some_and(|u| cred.uid() == u))
    }

    /// For the network and exec processes, whether the core's socket is
    /// the core's (sc-300): its peer runs as root or as us (tests,
    /// development). The run directory is the core's own, so nobody else
    /// can bind there first; this is the same check from the client's side.
    pub fn check_server_is_core(stream: &Stream) -> std::io::Result<()> {
        let me = rustix::process::geteuid().as_raw();
        match stream.peer_cred() {
            Ok(cred) if cred.uid() == 0 || cred.uid() == me => Ok(()),
            Ok(cred) => Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!(
                    "the core's socket is served by uid {}, not root: not using it",
                    cred.uid()
                ),
            )),
            Err(e) => Err(e),
        }
    }

    impl Listener {
        /// The next connection, and whether its peer may talk to the core.
        pub async fn accept(&mut self) -> std::io::Result<(Stream, bool)> {
            let (stream, _) = self.inner.accept().await?;
            let allowed = peer_is(&stream, self.peer_uid);
            Ok((stream, allowed))
        }
    }

    pub async fn connect(path: &Path) -> std::io::Result<Stream> {
        UnixStream::connect(path).await
    }

    pub fn connect_blocking(path: &Path) -> std::io::Result<BlockingStream> {
        let stream = BlockingStream::connect(path)?;
        stream.set_read_timeout(Some(std::time::Duration::from_secs(10)))?;
        Ok(stream)
    }
}

#[cfg(windows)]
mod imp {
    use super::Path;
    use interprocess::os::windows::named_pipe::tokio::{DuplexPipeStream, PipeListener};
    use interprocess::os::windows::named_pipe::{PipeListenerOptions, pipe_mode};
    use interprocess::os::windows::security_descriptor::SecurityDescriptor;

    pub type Stream = DuplexPipeStream<pipe_mode::Bytes>;
    pub type BlockingStream =
        interprocess::os::windows::named_pipe::DuplexPipeStream<pipe_mode::Bytes>;

    #[derive(Debug)]
    pub struct Listener {
        inner: PipeListener<pipe_mode::Bytes, pipe_mode::Bytes>,
    }

    /// Creates the core's pipe with its access list (see [`super::pipe_sddl`]).
    /// `_net_uid` has no meaning on Windows: the access list decides.
    pub fn bind(
        path: &Path,
        _net_uid: Option<u32>,
        _net_gid: Option<u32>,
    ) -> std::io::Result<Listener> {
        let sddl = super::pipe_sddl(&super::service_sid(super::NET_SERVICE));
        let wide = widestring::U16CString::from_str(&sddl)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
        let descriptor = SecurityDescriptor::deserialize(&wide)?;
        let mut options = PipeListenerOptions::new().path(path);
        options.security_descriptor = Some(descriptor);
        // Remote machines can't connect (PIPE_REJECT_REMOTE_CLIENTS).
        options.accept_remote = false;
        let inner = options.create_tokio_duplex::<pipe_mode::Bytes>()?;
        Ok(Listener { inner })
    }

    /// Creates the exec pipe: SYSTEM only (see [`super::EXEC_PIPE_SDDL`]).
    pub fn bind_exec(path: &Path) -> std::io::Result<Listener> {
        let wide = widestring::U16CString::from_str(super::EXEC_PIPE_SDDL)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
        let descriptor = SecurityDescriptor::deserialize(&wide)?;
        let mut options = PipeListenerOptions::new().path(path);
        options.security_descriptor = Some(descriptor);
        options.accept_remote = false;
        let inner = options.create_tokio_duplex::<pipe_mode::Bytes>()?;
        Ok(Listener { inner })
    }

    /// Creates the relay pipe (see [`super::relay_pipe_sddl`]).
    pub fn bind_relay(path: &Path, _relay_uid: Option<u32>) -> std::io::Result<Listener> {
        let sddl = super::relay_pipe_sddl(
            &super::service_sid(super::NET_SERVICE),
            &super::service_sid(super::RELAY_SERVICE),
        );
        let wide = widestring::U16CString::from_str(&sddl)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
        let descriptor = SecurityDescriptor::deserialize(&wide)?;
        let mut options = PipeListenerOptions::new().path(path);
        options.security_descriptor = Some(descriptor);
        options.accept_remote = false;
        let inner = options.create_tokio_duplex::<pipe_mode::Bytes>()?;
        Ok(Listener { inner })
    }

    /// Creates the core's scan pipe (see [`super::scan_pipe_sddl`]).
    pub fn bind_scan(path: &Path, _scan_uid: Option<u32>) -> std::io::Result<Listener> {
        let sddl = super::scan_pipe_sddl(&super::service_sid(super::SCAN_SERVICE));
        listen(path, &sddl)
    }

    /// Creates the results pipe (see [`super::results_pipe_sddl`]).
    pub fn bind_scan_results(path: &Path, _scan_uid: Option<u32>) -> std::io::Result<Listener> {
        let sddl = super::results_pipe_sddl(
            &super::service_sid(super::NET_SERVICE),
            &super::service_sid(super::SCAN_SERVICE),
        );
        listen(path, &sddl)
    }

    fn listen(path: &Path, sddl: &str) -> std::io::Result<Listener> {
        let wide = widestring::U16CString::from_str(sddl)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
        let descriptor = SecurityDescriptor::deserialize(&wide)?;
        let mut options = PipeListenerOptions::new().path(path);
        options.security_descriptor = Some(descriptor);
        options.accept_remote = false;
        let inner = options.create_tokio_duplex::<pipe_mode::Bytes>()?;
        Ok(Listener { inner })
    }

    /// For the scan process, whether the results pipe's server is the
    /// network service (against pipe squatting, as for the relay).
    pub fn check_server_is_net(stream: &Stream, _net_uid: Option<u32>) -> std::io::Result<()> {
        let owners = [super::service_sid(super::NET_SERVICE)];
        server_is(stream, super::NET_SERVICE, &owners, true)
            .map_err(|why| std::io::Error::new(std::io::ErrorKind::PermissionDenied, why))
    }

    /// SYSTEM, and the Administrators group: owners a standard account
    /// can't give a pipe it creates. The core runs as SYSTEM; a pipe made by
    /// SYSTEM (or an elevated administrator) is owned by one of these.
    const CORE_OWNERS: [&str; 2] = ["S-1-5-18", "S-1-5-32-544"];

    /// For the relay process, whether the relay pipe's server is the
    /// network service (sc-288). The pipe's access list keeps other
    /// accounts from opening the network process's pipe, but not from
    /// creating one by the same name first (pipe squatting). So the server
    /// must be the process the service manager has for `HuxleyAgentNet`,
    /// or one whose pipe is owned by the network service's SID (which only
    /// that service can make the owner), or this process (tests,
    /// development). `_uid` has no meaning on Windows.
    pub fn peer_is(stream: &Stream, _uid: Option<u32>) -> bool {
        let owners = [super::service_sid(super::NET_SERVICE)];
        server_is(stream, super::NET_SERVICE, &owners, true).is_ok()
    }

    /// For the network and exec processes, whether the core's pipe (or the
    /// exec pipe) is the core's (sc-300), against pipe squatting: a local
    /// process that creates `\\.\pipe\huxley-agent-core` before the core
    /// does could otherwise pose as the core, and on the exec pipe hand the
    /// exec process (SYSTEM) something to run.
    ///
    /// The server passes if it's the process the service manager has for
    /// `HuxleyAgentCore`, or this process (tests). Otherwise, when the core
    /// runs outside the service manager (a console, a test harness, a
    /// restart the service manager hasn't caught up with), the pipe's owner
    /// decides: it must be SYSTEM or Administrators, which a standard
    /// account can't set. The client reads the owner from its own end of
    /// the pipe; it couldn't open a SYSTEM process to ask its token.
    pub fn check_server_is_core(stream: &Stream) -> std::io::Result<()> {
        server_is(stream, super::CORE_SERVICE, &CORE_OWNERS, true)
            .map_err(|why| std::io::Error::new(std::io::ErrorKind::PermissionDenied, why))
    }

    /// Whether the pipe's server is `service`'s process, ours (when
    /// `allow_self`), or owns the pipe as one of `owners`. Fails closed:
    /// anything it can't find out refuses.
    pub(super) fn server_is<S: AsRef<str>>(
        stream: &Stream,
        service: &str,
        owners: &[S],
        allow_self: bool,
    ) -> Result<(), String> {
        use std::os::windows::io::AsHandle as _;
        let server = stream
            .server_process_id()
            .map_err(|e| format!("couldn't ask the pipe for its server: {e}"))?;
        if allow_self && server == std::process::id() {
            return Ok(());
        }
        if service_pid(service) == Some(server) {
            return Ok(());
        }
        let owner = huxley_agent_tpm_win::pipe::owner_sid(stream.as_handle()).map_err(|e| {
            format!("couldn't read the pipe's owner (server process {server}): {e}")
        })?;
        if owners
            .iter()
            .any(|o| o.as_ref().eq_ignore_ascii_case(&owner))
        {
            Ok(())
        } else {
            Err(format!(
                "the pipe's server (process {server}, owner {owner}) isn't {service}: not using it"
            ))
        }
    }

    /// The process ID of the running service `name`, if it runs.
    fn service_pid(name: &str) -> Option<u32> {
        use windows_service::service::ServiceAccess;
        use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
        let manager =
            ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT).ok()?;
        let service = manager
            .open_service(name, ServiceAccess::QUERY_STATUS)
            .ok()?;
        service.query_status().ok()?.process_id
    }

    impl Listener {
        /// The next connection; the access list already decided who may
        /// open the pipe.
        pub async fn accept(&mut self) -> std::io::Result<(Stream, bool)> {
            Ok((self.inner.accept().await?, true))
        }
    }

    pub async fn connect(path: &Path) -> std::io::Result<Stream> {
        DuplexPipeStream::connect_by_path(path).await
    }

    pub fn connect_blocking(path: &Path) -> std::io::Result<BlockingStream> {
        BlockingStream::connect_by_path(path)
    }
}

pub use imp::{
    BlockingStream, Listener, Stream, bind, bind_exec, bind_relay, bind_scan, bind_scan_results,
    check_server_is_core, check_server_is_net, connect, connect_blocking, peer_is,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_sids_match_windows() {
        // Known values: `sc showsid TrustedInstaller`, `sc showsid WinDefend`.
        assert_eq!(
            service_sid("TrustedInstaller"),
            "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464"
        );
        assert_eq!(
            service_sid("trustedinstaller"),
            service_sid("TrustedInstaller")
        );
        assert!(pipe_sddl("S-1-5-80-1").starts_with("D:P(D;;GA;;;NU)"));
        // The exec pipe admits SYSTEM only: no service SID, so not the
        // network process.
        assert!(!EXEC_PIPE_SDDL.contains("S-1-5-80"));
        // The relay pipe names the relay service read/write only, and the
        // core's pipe doesn't name it at all.
        let relay = service_sid(RELAY_SERVICE);
        assert!(relay_pipe_sddl("S-1-5-80-1", &relay).ends_with(&format!("(A;;GRGW;;;{relay})")));
        assert!(!pipe_sddl(&service_sid(NET_SERVICE)).contains(&relay));
        // The scan service reaches the core's scan pipe and the results
        // pipe, read/write only; the network service isn't on the scan
        // pipe, and the scan service isn't on the core's.
        let scan = service_sid(SCAN_SERVICE);
        let net = service_sid(NET_SERVICE);
        assert!(scan_pipe_sddl(&scan).ends_with(&format!("(A;;GRGW;;;{scan})")));
        assert!(!scan_pipe_sddl(&scan).contains(&net));
        assert!(results_pipe_sddl(&net, &scan).ends_with(&format!("(A;;GRGW;;;{scan})")));
        assert!(!pipe_sddl(&net).contains(&scan));
    }

    /// The core's scan socket is the scan user's alone (ADR-158).
    #[cfg(unix)]
    #[tokio::test]
    async fn the_scan_socket_is_owner_only() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scan.sock");
        let mut listener = bind_scan(&path, None).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let accept = tokio::spawn(async move { listener.accept().await.map(|(_, ok)| ok) });
        let stream = connect(&path).await.unwrap();
        check_server_is_core(&stream).unwrap();
        check_server_is_net(&stream, None).unwrap();
        assert!(accept.await.unwrap().unwrap(), "our own uid may talk");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_exec_socket_is_owner_only() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("exec.sock");
        let _listener = bind_exec(&path).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    /// The network process's check of the core's socket (sc-300): a peer
    /// running as us passes.
    #[cfg(unix)]
    #[tokio::test]
    async fn the_cores_socket_is_checked() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("core.sock");
        let mut listener = bind(&path, None, None).unwrap();
        let accept = tokio::spawn(async move { listener.accept().await.map(drop) });
        let stream = connect(&path).await.unwrap();
        check_server_is_core(&stream).unwrap();
        accept.await.unwrap().unwrap();
    }

    /// The relay process's check of the relay pipe's server (sc-288): the
    /// pipe tells the server's process ID. Here the server is this process.
    /// (A pipe from another process that isn't the network service, as a
    /// squatter's would be, fails the check; that needs two processes.)
    #[cfg(windows)]
    #[tokio::test]
    async fn the_relay_pipe_server_is_checked() {
        use interprocess::os::windows::named_pipe::{PipeListenerOptions, pipe_mode};
        let path = std::path::PathBuf::from(format!(
            r"\\.\pipe\huxley-agent-test-{}",
            uuid::Uuid::new_v4()
        ));
        let listener = PipeListenerOptions::new()
            .path(path.as_path())
            .create_tokio_duplex::<pipe_mode::Bytes>()
            .unwrap();
        let accept = tokio::spawn(async move { listener.accept().await.map(drop) });
        let stream = connect(&path).await.unwrap();
        assert!(peer_is(&stream, None));
        check_server_is_core(&stream).unwrap();
        accept.await.unwrap().unwrap();
    }

    /// This process's user SID, from `whoami`.
    #[cfg(windows)]
    fn my_sid() -> String {
        let out = std::process::Command::new("whoami")
            .args(["/user", "/fo", "csv", "/nh"])
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        let sid = text.trim().rsplit(',').next().unwrap().trim_matches('"');
        assert!(sid.starts_with("S-1-5-"), "{text}");
        sid.to_owned()
    }

    /// A pipe owned by `owner` (`None`: the default), open to everyone,
    /// and a client's end of it. `None` if this account can't make that
    /// owner.
    #[cfg(windows)]
    async fn pipe_owned_by(owner: Option<&str>) -> Option<Stream> {
        use interprocess::os::windows::named_pipe::{PipeListenerOptions, pipe_mode};
        use interprocess::os::windows::security_descriptor::SecurityDescriptor;
        let path = std::path::PathBuf::from(format!(
            r"\\.\pipe\huxley-agent-test-{}",
            uuid::Uuid::new_v4()
        ));
        let mut options = PipeListenerOptions::new().path(path.as_path());
        if let Some(owner) = owner {
            let sddl = format!("O:{owner}D:(A;;GA;;;WD)");
            let wide = widestring::U16CString::from_str(&sddl).unwrap();
            options.security_descriptor = Some(SecurityDescriptor::deserialize(&wide).unwrap());
        }
        let listener = match options.create_tokio_duplex::<pipe_mode::Bytes>() {
            Ok(l) => l,
            Err(e) => {
                eprintln!("can't create a pipe owned by {owner:?}: {e}");
                return None;
            }
        };
        tokio::spawn(async move {
            let _held = listener.accept().await;
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        });
        Some(connect(&path).await.unwrap())
    }

    /// The core's pipe check without its this-process shortcut, as the
    /// network process sees a pipe from another process (sc-300): owned by
    /// an ordinary account (a squatter's), refused; owned by
    /// Administrators or SYSTEM, accepted. The runner is an elevated
    /// administrator, so it can make Administrators the owner but not
    /// SYSTEM.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_pipe_owned_by_an_ordinary_account_isnt_the_cores() {
        let core_owners = ["S-1-5-18", "S-1-5-32-544"];
        let me = my_sid();
        let squatter = pipe_owned_by(Some(&me)).await.unwrap();
        assert_eq!(
            huxley_agent_tpm_win::pipe::owner_sid({
                use std::os::windows::io::AsHandle as _;
                squatter.as_handle()
            })
            .unwrap(),
            me
        );
        let why = imp::server_is(&squatter, CORE_SERVICE, &core_owners, false).unwrap_err();
        assert!(why.contains(&me), "{why}");
        // The relay's check: not the network service's SID either.
        let net = [service_sid(NET_SERVICE)];
        assert!(imp::server_is(&squatter, NET_SERVICE, &net, false).is_err());
        // Its own process still passes, as in tests.
        assert!(imp::server_is(&squatter, CORE_SERVICE, &core_owners, true).is_ok());

        match pipe_owned_by(Some("BA")).await {
            Some(admins) => {
                assert!(imp::server_is(&admins, CORE_SERVICE, &core_owners, false).is_ok());
                assert!(imp::server_is(&admins, NET_SERVICE, &net, false).is_err());
            }
            None => eprintln!("not elevated: skipped the Administrators-owned pipe"),
        }
        // SYSTEM can't be made the owner without SeRestorePrivilege, so a
        // squatter can't claim it.
        assert!(pipe_owned_by(Some("SY")).await.is_none());
    }
}
