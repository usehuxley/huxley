//! The WinHTTP calls for proxy discovery (sc-248): the Internet Settings
//! proxy, WinHTTP's own (`netsh winhttp set proxy`), and a URL's proxy from
//! a PAC file or WPAD, which WinHTTP fetches and evaluates itself. Every
//! string WinHTTP returns is copied and then freed with `GlobalFree`; the
//! session handle is closed on drop.
#![allow(unsafe_code)]

use windows_sys::Win32::Foundation::{GetLastError, GlobalFree};
use windows_sys::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_NAMED_PROXY, WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_AUTO_DETECT_TYPE_DHCP,
    WINHTTP_AUTO_DETECT_TYPE_DNS_A, WINHTTP_AUTOPROXY_AUTO_DETECT, WINHTTP_AUTOPROXY_CONFIG_URL,
    WINHTTP_AUTOPROXY_OPTIONS, WINHTTP_CURRENT_USER_IE_PROXY_CONFIG, WINHTTP_PROXY_INFO,
    WinHttpCloseHandle, WinHttpGetDefaultProxyConfiguration, WinHttpGetIEProxyConfigForCurrentUser,
    WinHttpGetProxyForUrl, WinHttpOpen,
};
use windows_sys::core::PWSTR;

use crate::{Error, IeConfig, ProxyConfig};

/// The last Win32 error as an [`Error`].
fn last(doing: &'static str) -> Error {
    // SAFETY: no arguments; reads the calling thread's last error.
    let code = unsafe { GetLastError() };
    Error {
        doing,
        code: i32::from_ne_bytes(code.to_ne_bytes()),
    }
}

/// A NUL-terminated UTF-16 string.
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Copies a string WinHTTP allocated, then frees it. Null: `None`.
fn take(p: PWSTR) -> Option<String> {
    if p.is_null() {
        return None;
    }
    let mut len = 0usize;
    loop {
        // SAFETY: WinHTTP returns NUL-terminated strings, and we stop at
        // the NUL, so `p + len` stays within the allocation.
        let at = unsafe { p.add(len) };
        // SAFETY: `at` points at an initialised u16 of that string.
        if unsafe { at.read() } == 0 {
            break;
        }
        len += 1;
    }
    // SAFETY: `p` points at `len` initialised u16s (counted above).
    let units = unsafe { std::slice::from_raw_parts(p, len) };
    let text = String::from_utf16_lossy(units);
    // SAFETY: the string was allocated by WinHTTP with GlobalAlloc, and is
    // freed once, here, after the copy above.
    let _ = unsafe { GlobalFree(p.cast()) };
    Some(text).filter(|t| !t.trim().is_empty())
}

/// The Internet Settings proxy configuration WinHTTP reads for this
/// account (the machine's, when policy keeps proxy settings per machine).
pub fn ie_config() -> Result<IeConfig, Error> {
    let mut c = WINHTTP_CURRENT_USER_IE_PROXY_CONFIG::default();
    // SAFETY: `c` is a valid, zeroed out struct; WinHTTP fills it in.
    if unsafe { WinHttpGetIEProxyConfigForCurrentUser(&raw mut c) } == 0 {
        return Err(last("WinHttpGetIEProxyConfigForCurrentUser"));
    }
    Ok(IeConfig {
        auto_detect: c.fAutoDetect != 0,
        auto_config_url: take(c.lpszAutoConfigUrl),
        proxy: take(c.lpszProxy),
        bypass: take(c.lpszProxyBypass),
    })
}

/// WinHTTP's own default proxy (`netsh winhttp set proxy`).
pub fn default_config() -> Result<ProxyConfig, Error> {
    let mut info = WINHTTP_PROXY_INFO::default();
    // SAFETY: `info` is a valid, zeroed out struct; WinHTTP fills it in.
    if unsafe { WinHttpGetDefaultProxyConfiguration(&raw mut info) } == 0 {
        return Err(last("WinHttpGetDefaultProxyConfiguration"));
    }
    let proxy = take(info.lpszProxy);
    let bypass = take(info.lpszProxyBypass);
    Ok(if info.dwAccessType == WINHTTP_ACCESS_TYPE_NAMED_PROXY {
        ProxyConfig { proxy, bypass }
    } else {
        ProxyConfig::default()
    })
}

/// A WinHTTP session, closed on drop.
struct Session(*mut core::ffi::c_void);

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: the handle came from WinHttpOpen and is closed once, here.
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// The proxy list for `url` from a PAC file (`pac_url`) and/or WPAD
/// (`auto_detect`), evaluated by WinHTTP. `None`: go direct.
pub fn proxy_for_url(
    url: &str,
    auto_detect: bool,
    pac_url: Option<&str>,
) -> Result<Option<String>, Error> {
    let agent = wide("huxley-agent");
    // SAFETY: a static NUL-terminated agent name; no proxy, so the name and
    // bypass are null; synchronous (no flags).
    let handle = unsafe {
        WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_NO_PROXY,
            std::ptr::null(),
            std::ptr::null(),
            0,
        )
    };
    if handle.is_null() {
        return Err(last("WinHttpOpen"));
    }
    let session = Session(handle);
    let url = wide(url);
    let pac = pac_url.map(wide);
    let mut options = WINHTTP_AUTOPROXY_OPTIONS::default();
    if auto_detect {
        options.dwFlags |= WINHTTP_AUTOPROXY_AUTO_DETECT;
        options.dwAutoDetectFlags = WINHTTP_AUTO_DETECT_TYPE_DHCP | WINHTTP_AUTO_DETECT_TYPE_DNS_A;
    }
    if let Some(pac) = &pac {
        options.dwFlags |= WINHTTP_AUTOPROXY_CONFIG_URL;
        options.lpszAutoConfigUrl = pac.as_ptr();
    }
    // Never send the machine's credentials to whoever serves the PAC file.
    options.fAutoLogonIfChallenged = 0;
    let mut info = WINHTTP_PROXY_INFO::default();
    // SAFETY: a live session; `url` and `pac` are NUL-terminated and
    // outlive the call; `options` and `info` are valid structs.
    let ok =
        unsafe { WinHttpGetProxyForUrl(session.0, url.as_ptr(), &raw mut options, &raw mut info) };
    if ok == 0 {
        return Err(last("WinHttpGetProxyForUrl"));
    }
    let proxy = take(info.lpszProxy);
    let _ = take(info.lpszProxyBypass);
    Ok(if info.dwAccessType == WINHTTP_ACCESS_TYPE_NAMED_PROXY {
        proxy
    } else {
        None
    })
}
