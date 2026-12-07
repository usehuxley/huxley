//! The local channel between the core and the network process
//! (§6.10.4.2), per platform:
//!
//! - **Unix:** a socket (0660, the network process's group), and the peer's
//!   uid checked on every connection.
//! - **Windows:** a named pipe whose access list admits only SYSTEM (the
//!   core) and the network service's own SID, and refuses network logons,
//!   so nothing else on the machine (or off it) can open it.

use std::path::Path;

/// The Windows service names (and so their service SIDs).
pub const CORE_SERVICE: &str = "HuxleyAgentCore";
pub const NET_SERVICE: &str = "HuxleyAgentNet";
pub const EXEC_SERVICE: &str = "HuxleyAgentExec";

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

#[cfg(unix)]
mod imp {
    use super::Path;
    use tokio::net::{UnixListener, UnixStream};

    pub type Stream = UnixStream;
    pub type BlockingStream = std::os::unix::net::UnixStream;

    #[derive(Debug)]
    pub struct Listener {
        inner: UnixListener,
        /// The network process's uid; the core's own uid is always allowed.
        net_uid: Option<u32>,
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
        Ok(Listener { inner, net_uid })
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
            net_uid: None,
        })
    }

    impl Listener {
        /// The next connection, and whether its peer may talk to the core.
        pub async fn accept(&mut self) -> std::io::Result<(Stream, bool)> {
            let (stream, _) = self.inner.accept().await?;
            let me = rustix::process::geteuid().as_raw();
            let allowed = stream.peer_cred().is_ok_and(|cred| {
                cred.uid() == me || self.net_uid.is_some_and(|uid| cred.uid() == uid)
            });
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

pub use imp::{BlockingStream, Listener, Stream, bind, bind_exec, connect, connect_blocking};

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
}
