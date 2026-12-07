//! Applying agent updates (design §6.10.6). The core checks everything:
//! the update metadata (TUF, from the root pinned at install), that the
//! offered release is newer and for this platform, and the downloaded
//! file's length and SHA-384. The network process only carries bytes. The
//! exec process then hands the verified package to the platform's own
//! installer, started apart from itself so the package's service restarts
//! don't stop it half way.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// This device's release platform: OS, architecture and package format,
/// e.g. `linux-x86_64-deb`, `macos-universal-pkg`, `windows-x86_64-msi`.
pub fn platform() -> Option<String> {
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x86_64",
        "aarch64" => "aarch64",
        _ => return None,
    };
    match std::env::consts::OS {
        "linux" => {
            let format = if Path::new("/usr/bin/dpkg").exists() {
                "deb"
            } else if Path::new("/usr/bin/rpm").exists() {
                "rpm"
            } else {
                return None;
            };
            Some(format!("linux-{arch}-{format}"))
        }
        "macos" => Some("macos-universal-pkg".into()),
        "windows" => Some(format!("windows-{arch}-msi")),
        _ => None,
    }
}

/// The package format at the end of a platform string.
pub fn format_of(platform: &str) -> Option<&str> {
    platform
        .rsplit('-')
        .next()
        .filter(|f| matches!(*f, "deb" | "rpm" | "pkg" | "msi"))
}

/// Whether a release's name is a plain file name: it names the file the
/// download is kept in.
pub fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'+'))
}

/// A release being downloaded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Download {
    pub target: String,
    pub version: String,
    pub length: u64,
    pub sha384: String,
    pub received: u64,
}

/// A verified package waiting for the exec process to install it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingInstall {
    pub path: PathBuf,
    pub format: String,
    pub version: String,
}

/// The installer for a package, started apart from the exec process (its
/// own systemd unit on Linux; its own process group elsewhere).
pub fn installer(format: &str, package: &Path) -> Option<(String, Vec<String>)> {
    let p = package.display().to_string();
    let systemd_run = |cmd: &[&str]| {
        let mut args: Vec<String> = ["--collect", "--unit=huxley-agent-update", "--"]
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        args.extend(cmd.iter().map(|s| (*s).to_owned()));
        ("/usr/bin/systemd-run".to_owned(), args)
    };
    match format {
        "deb" => Some(systemd_run(&["/usr/bin/dpkg", "-i", &p])),
        "rpm" => Some(systemd_run(&["/usr/bin/rpm", "-U", "--force", &p])),
        "pkg" => Some((
            "/usr/sbin/installer".into(),
            vec!["-pkg".into(), p, "-target".into(), "/".into()],
        )),
        "msi" => Some((
            "msiexec.exe".into(),
            vec!["/i".into(), p, "/qn".into(), "/norestart".into()],
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installers_run_apart_with_the_right_tool() {
        let (prog, args) = installer("deb", Path::new("/var/lib/x/a.deb")).unwrap();
        assert_eq!(prog, "/usr/bin/systemd-run");
        assert_eq!(args.last().unwrap(), "/var/lib/x/a.deb");
        assert!(args.contains(&"/usr/bin/dpkg".to_owned()));
        assert_eq!(
            installer("msi", Path::new("C:\\a.msi")).unwrap().0,
            "msiexec.exe"
        );
        assert!(installer("exe", Path::new("a.exe")).is_none());
        assert_eq!(format_of("linux-x86_64-rpm"), Some("rpm"));
        assert_eq!(format_of("linux-x86_64"), None);
        assert!(plain_name("huxley-agent_1.2.0_amd64.deb"));
        for bad in ["", "../etc/passwd", "a/b", ".hidden", "a\\b"] {
            assert!(!plain_name(bad), "{bad}");
        }
    }
}
