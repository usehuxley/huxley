//! Finding the proxy to reach the gateway through (sc-248, design
//! §6.10.4.3), for the network process. In order:
//!
//! 1. `HTTPS_PROXY` (or `https_proxy`, then `ALL_PROXY`) from the network
//!    process's environment, unless `NO_PROXY` covers the gateway.
//! 2. The operating system's settings:
//!    - **Windows:** the WinHTTP and Internet Settings proxy (manual, a PAC
//!      file, or WPAD auto-detection), evaluated by WinHTTP itself.
//!    - **macOS:** a PAC file (`proxy_pac`, or the system's automatic proxy
//!      configuration URL), evaluated by CFNetwork (`crate::pac`); else the
//!      system's HTTPS proxy and its exceptions (`scutil --proxy`).
//!      Auto-discovery (WPAD) isn't done.
//!    - **Linux:** the environment only (no PAC: that would need a
//!      JavaScript engine in the agent; `proxy_pac` warns that it's
//!      ignored).
//!
//! Credentials from agent.toml go only to the configured `proxy`, never to
//! a proxy found here (a WPAD answer can come from anyone on the LAN); a
//! proxy URL in the environment may carry its own (`http://user:pass@…`).
//! Whatever is found, the TLS to the gateway runs inside the tunnel and
//! checks the pinned CA, so a wrong proxy can only fail the connection.

use std::net::IpAddr;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use huxley_agent_proto::client::Proxy;

use crate::relay::Cidr;

/// What the config says about looking for a proxy.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lookup {
    /// Look at the environment and the OS settings at all.
    pub enabled: bool,
    /// A PAC file to evaluate (Windows and macOS), from agent.toml.
    pub pac_url: Option<String>,
    /// Ask WPAD for one (Windows), even if Internet Settings don't say to.
    pub auto_detect: bool,
}

/// A `Proxy-Authorization` value for HTTP Basic.
pub fn basic(username: &str, password: &str) -> String {
    format!(
        "Basic {}",
        STANDARD.encode(format!("{username}:{password}"))
    )
}

/// A proxy from a URL or `host:port` (`http://user:pass@host:port/`).
/// `None` for schemes the agent can't tunnel through (`https://`,
/// `socks5://`) and for anything that isn't a proxy address.
pub fn parse_proxy(text: &str) -> Option<Proxy> {
    let text = text.trim();
    let rest = match text.split_once("://") {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("http") => rest,
        Some(_) => return None,
        None => text,
    };
    let rest = rest.trim_end_matches('/');
    let (userinfo, hostport) = match rest.rsplit_once('@') {
        Some((u, h)) => (Some(u), h),
        None => (None, rest),
    };
    if hostport.is_empty() || hostport.contains(['/', '?', '#', ' ']) {
        return None;
    }
    let address = if has_port(hostport) {
        hostport.to_owned()
    } else {
        format!("{hostport}:80")
    };
    let (host, _) = address.rsplit_once(':')?;
    if host.is_empty() {
        return None;
    }
    let authorization = userinfo.and_then(|u| {
        let (user, pass) = u.split_once(':').unwrap_or((u, ""));
        let user = percent_decode(user)?;
        (!user.is_empty()).then(|| basic(&user, &percent_decode(pass).unwrap_or_default()))
    });
    Some(Proxy {
        address,
        authorization,
        system: true,
    })
}

/// Whether `host:port` (or `[v6]:port`) ends in a port.
fn has_port(hostport: &str) -> bool {
    if let Some(rest) = hostport.strip_prefix('[') {
        return rest
            .split_once("]:")
            .is_some_and(|(_, p)| p.parse::<u16>().is_ok());
    }
    hostport
        .rsplit_once(':')
        .is_some_and(|(h, p)| !h.contains(':') && p.parse::<u16>().is_ok())
}

fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = s.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// A bypass list: `NO_PROXY` (commas), Windows' `ProxyOverride` and
/// WinHTTP's bypass (semicolons or spaces), macOS' exceptions.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Bypass {
    entries: Vec<String>,
    /// `<local>` (Windows) or `ExcludeSimpleHostnames` (macOS): names
    /// without a dot.
    simple_names: bool,
}

impl Bypass {
    pub fn parse(text: &str) -> Self {
        let mut bypass = Self::default();
        for entry in text
            .split([',', ';', ' ', '\t', '\n'])
            .map(str::trim)
            .filter(|e| !e.is_empty())
        {
            if entry.eq_ignore_ascii_case("<local>") {
                bypass.simple_names = true;
            } else {
                bypass.entries.push(entry.to_ascii_lowercase());
            }
        }
        bypass
    }

    #[must_use]
    pub fn with_simple_names(mut self, on: bool) -> Self {
        self.simple_names |= on;
        self
    }

    /// Whether `target` (`host:port`) skips the proxy.
    pub fn covers(&self, target: &str) -> bool {
        let (host, port) = split_target(target);
        let host = host.to_ascii_lowercase();
        if self.simple_names && !host.contains(['.', ':']) {
            return true;
        }
        let ip = host.parse::<IpAddr>().ok();
        self.entries.iter().any(|entry| {
            if entry == "*" {
                return true;
            }
            // An entry may name a port: `host:8444`.
            let (name, want_port) = match split_target(entry) {
                (n, Some(p)) => (n, Some(p)),
                _ => (entry.as_str(), None),
            };
            if want_port.is_some() && want_port != port {
                return false;
            }
            let name = name.trim_start_matches("*.").trim_start_matches('.');
            if let (Some(ip), Some(net)) = (ip, cidr(name)) {
                return net.contains(ip);
            }
            if name.contains('*') {
                return glob(name, &host);
            }
            host == name || host.ends_with(&format!(".{name}"))
        })
    }
}

/// `host:port` into its parts; `[v6]:port` too.
fn split_target(target: &str) -> (&str, Option<u16>) {
    if let Some(rest) = target.strip_prefix('[')
        && let Some((h, p)) = rest.split_once("]:")
    {
        return (h, p.parse().ok());
    }
    match target.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') => match p.parse() {
            Ok(p) => (h, Some(p)),
            Err(_) => (target, None),
        },
        _ => (target, None),
    }
}

/// A network from a bypass entry: `10.0.0.0/8`, an address, or macOS'
/// short form `169.254/16`.
fn cidr(entry: &str) -> Option<Cidr> {
    if let Some(c) = Cidr::parse(entry) {
        return Some(c);
    }
    let (addr, prefix) = entry.split_once('/')?;
    let mut parts: Vec<&str> = addr.split('.').collect();
    if parts.is_empty() || parts.len() > 4 || parts.iter().any(|p| p.parse::<u8>().is_err()) {
        return None;
    }
    while parts.len() < 4 {
        parts.push("0");
    }
    Cidr::parse(&format!("{}/{prefix}", parts.join(".")))
}

/// `*` matches any run of characters (Windows-style `10.*`, `*.corp`).
fn glob(pattern: &str, text: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    let mut rest = text;
    for (i, part) in parts.iter().enumerate() {
        if i == 0 {
            let Some(r) = rest.strip_prefix(part) else {
                return false;
            };
            rest = r;
        } else if i == parts.len() - 1 {
            return rest.ends_with(part);
        } else if let Some(at) = rest.find(part) {
            rest = &rest[at + part.len()..];
        } else {
            return false;
        }
    }
    rest.is_empty()
}

/// The proxy from the environment for `target`, if any: `HTTPS_PROXY`,
/// `https_proxy`, then `ALL_PROXY`/`all_proxy`, unless `NO_PROXY` covers
/// the target. `var` reads a variable (the process environment, or a
/// test's).
pub fn from_env(target: &str, var: impl Fn(&str) -> Option<String>) -> Option<Proxy> {
    let first = |names: &[&str]| {
        names
            .iter()
            .find_map(|n| var(n).filter(|v| !v.trim().is_empty()))
    };
    let value = first(&["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"])?;
    if let Some(no) = first(&["NO_PROXY", "no_proxy"])
        && Bypass::parse(&no).covers(target)
    {
        return None;
    }
    let proxy = parse_proxy(&value);
    if proxy.is_none() {
        tracing::warn!("HTTPS_PROXY isn't an http:// proxy the agent can use; ignoring it");
    }
    proxy
}

/// A Windows proxy list (`ProxyServer`, WinHTTP's, or a PAC answer):
/// `host:port`, `http=a:1;https=b:2`, or several separated by `;`.
/// Returns the ones for HTTPS, in order.
pub fn parse_windows_list(text: &str) -> Vec<Proxy> {
    let entries: Vec<&str> = text
        .split([';', ' ', '\t'])
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .collect();
    let https: Vec<&str> = entries
        .iter()
        .filter_map(|e| e.split_once('='))
        .filter(|(s, _)| s.eq_ignore_ascii_case("https"))
        .map(|(_, v)| v)
        .collect();
    let chosen: Vec<&str> = if https.is_empty() {
        entries.into_iter().filter(|e| !e.contains('=')).collect()
    } else {
        https
    };
    chosen
        .into_iter()
        .filter_map(|e| {
            // The proxy itself is plain HTTP, whatever scheme names it.
            let e = e
                .strip_prefix("http://")
                .or_else(|| e.strip_prefix("https://"))
                .unwrap_or(e);
            parse_proxy(e).map(|p| Proxy {
                authorization: None,
                ..p
            })
        })
        .collect()
}

/// The settings in `scutil --proxy` output (macOS): its values, and the
/// exceptions list.
fn scutil_values(text: &str) -> (std::collections::HashMap<String, String>, Vec<String>) {
    let mut values = std::collections::HashMap::new();
    let mut exceptions = Vec::new();
    let mut in_exceptions = false;
    for line in text.lines() {
        let line = line.trim();
        if in_exceptions {
            if line == "}" {
                in_exceptions = false;
            } else if let Some((_, v)) = line.split_once(" : ") {
                exceptions.push(v.trim().to_owned());
            }
            continue;
        }
        if let Some((k, v)) = line.split_once(" : ") {
            let (k, v) = (k.trim(), v.trim());
            if k == "ExceptionsList" {
                in_exceptions = v.starts_with("<array>");
            } else {
                values.insert(k.to_owned(), v.to_owned());
            }
        }
    }
    (values, exceptions)
}

/// What `scutil --proxy` says about automatic configuration (macOS): the
/// PAC file's URL, when one is set and on, and whether auto-discovery
/// (WPAD) is on.
pub fn scutil_auto(text: &str) -> (Option<String>, bool) {
    let (values, _) = scutil_values(text);
    let on = |k: &str| values.get(k).is_some_and(|v| v == "1");
    let pac = values
        .get("ProxyAutoConfigURLString")
        .filter(|u| on("ProxyAutoConfigEnable") && !u.is_empty())
        .cloned();
    (pac, on("ProxyAutoDiscoveryEnable"))
}

/// A proxy list from `scutil --proxy` (macOS): the HTTPS proxy, unless the
/// exceptions cover `target`.
pub fn parse_scutil(text: &str, target: &str) -> Vec<Proxy> {
    let (values, exceptions) = scutil_values(text);
    let on = |k: &str| values.get(k).is_some_and(|v| v == "1");
    if !on("HTTPSEnable") {
        return Vec::new();
    }
    let Some(host) = values.get("HTTPSProxy").filter(|h| !h.is_empty()) else {
        return Vec::new();
    };
    let bypass =
        Bypass::parse(&exceptions.join(",")).with_simple_names(on("ExcludeSimpleHostnames"));
    if bypass.covers(target) {
        return Vec::new();
    }
    let port = values.get("HTTPSPort").map_or("80", String::as_str);
    parse_proxy(&format!("{host}:{port}")).into_iter().collect()
}

/// The system proxies to try for `gateway` (`host:port`), in order, none
/// if the lookup is off. Blocking (WinHTTP may fetch a PAC file): call it
/// off the async runtime.
pub fn system(gateway: &str, lookup: &Lookup) -> Vec<Proxy> {
    if !lookup.enabled {
        return Vec::new();
    }
    let mut found: Vec<Proxy> = from_env(gateway, |n| std::env::var(n).ok())
        .into_iter()
        .collect();
    found.extend(os(gateway, lookup));
    let mut seen = std::collections::HashSet::new();
    found.retain(|p| seen.insert(p.address.to_ascii_lowercase()));
    found
}

#[cfg(windows)]
fn os(gateway: &str, lookup: &Lookup) -> Vec<Proxy> {
    use huxley_agent_tpm_win::winhttp;
    let url = format!("https://{gateway}/");
    let ie = winhttp::ie_config().unwrap_or_default();
    let pac = lookup.pac_url.clone().or(ie.auto_config_url.clone());
    let auto_detect = lookup.auto_detect || ie.auto_detect;
    // A PAC file or WPAD first: they decide per URL.
    if pac.is_some() || auto_detect {
        match winhttp::proxy_for_url(&url, auto_detect, pac.as_deref()) {
            Ok(Some(list)) => return parse_windows_list(&list),
            // The script said DIRECT.
            Ok(None) => return Vec::new(),
            Err(e) => tracing::warn!(error = %e, "couldn't evaluate the proxy auto-config"),
        }
    }
    let mut found = Vec::new();
    for (proxy, bypass) in [
        (ie.proxy, ie.bypass),
        winhttp::default_config()
            .map(|d| (d.proxy, d.bypass))
            .unwrap_or_default(),
    ] {
        if let Some(proxy) = proxy
            && !Bypass::parse(bypass.as_deref().unwrap_or_default()).covers(gateway)
        {
            found.extend(parse_windows_list(&proxy));
        }
    }
    found
}

#[cfg(target_os = "macos")]
fn os(gateway: &str, lookup: &Lookup) -> Vec<Proxy> {
    let text = match std::process::Command::new("/usr/sbin/scutil")
        .arg("--proxy")
        .output()
    {
        Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout).into_owned(),
        Ok(_) | Err(_) => String::new(),
    };
    let (system_pac, discovery) = scutil_auto(&text);
    if discovery && lookup.pac_url.is_none() && system_pac.is_none() {
        tracing::warn!(
            "this Mac uses proxy auto-discovery (WPAD), which the agent doesn't do: set proxy_pac or proxy in agent.toml"
        );
    }
    // A PAC file first, as on Windows: it decides per URL.
    if let Some(pac) = lookup.pac_url.clone().or(system_pac) {
        match crate::pac::proxies(&pac, &format!("https://{gateway}/")) {
            Ok(found) => return found,
            Err(e) => tracing::warn!(error = %e, "couldn't evaluate the proxy auto-config"),
        }
    }
    parse_scutil(&text, gateway)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn os(_gateway: &str, _lookup: &Lookup) -> Vec<Proxy> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none() -> Vec<Proxy> {
        Vec::new()
    }

    fn addr(p: Option<Proxy>) -> Option<String> {
        p.map(|p| p.address)
    }

    #[test]
    fn proxy_urls_are_parsed() {
        assert_eq!(
            addr(parse_proxy("proxy:3128")).as_deref(),
            Some("proxy:3128")
        );
        assert_eq!(
            addr(parse_proxy("http://proxy.corp:8080/")).as_deref(),
            Some("proxy.corp:8080")
        );
        assert_eq!(
            addr(parse_proxy("HTTP://proxy")).as_deref(),
            Some("proxy:80")
        );
        assert_eq!(
            addr(parse_proxy("[fd00::1]:3128")).as_deref(),
            Some("[fd00::1]:3128")
        );
        assert!(
            parse_proxy("https://proxy:443").is_none(),
            "TLS to the proxy isn't supported"
        );
        assert!(parse_proxy("socks5://proxy:1080").is_none());
        assert!(parse_proxy("").is_none());
        assert!(parse_proxy("http://proxy:3128/path").is_none());
        let with = parse_proxy("http://al%40corp:p%3Ass@proxy:3128").unwrap();
        assert_eq!(with.address, "proxy:3128");
        assert_eq!(
            with.authorization.as_deref(),
            Some(basic("al@corp", "p:ss").as_str())
        );
        assert_eq!(
            basic("Aladdin", "open sesame"),
            "Basic QWxhZGRpbjpvcGVuIHNlc2FtZQ=="
        );
        assert!(parse_proxy("proxy:3128").unwrap().authorization.is_none());
    }

    #[test]
    fn bypass_lists_match_like_curl_and_windows() {
        let gw = "agents.example.com:8444";
        for (list, covered) in [
            ("", false),
            ("*", true),
            ("example.com", true),
            (".example.com", true),
            ("*.example.com", true),
            ("ample.com", false),
            ("agents.example.com:8444", true),
            ("agents.example.com:443", false),
            ("other.com, example.com", true),
            ("other.com;agents.*", true),
            ("<local>", false),
        ] {
            assert_eq!(Bypass::parse(list).covers(gw), covered, "{list:?}");
        }
        assert!(Bypass::parse("<local>").covers("gateway:8444"));
        assert!(Bypass::parse("10.0.0.0/8").covers("10.1.2.3:8444"));
        assert!(Bypass::parse("10.*").covers("10.1.2.3:8444"));
        assert!(!Bypass::parse("10.0.0.0/8").covers("11.1.2.3:8444"));
        assert!(Bypass::parse("169.254/16").covers("169.254.1.1:8444"));
        assert!(Bypass::parse("192.168.1.5").covers("192.168.1.5:8444"));
        assert!(Bypass::parse("fd00::/8").covers("[fd12::1]:8444"));
        assert!(
            Bypass::parse("*.local")
                .with_simple_names(true)
                .covers("printer:631")
        );
    }

    #[test]
    fn the_environment_names_the_proxy() {
        let gw = "agents.example.com:8444";
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |n: &str| {
                pairs
                    .iter()
                    .find(|(k, _)| *k == n)
                    .map(|(_, v)| (*v).to_owned())
            }
        };
        assert!(from_env(gw, env(&[])).is_none());
        assert_eq!(
            addr(from_env(gw, env(&[("HTTPS_PROXY", "http://p:3128")]))).as_deref(),
            Some("p:3128")
        );
        assert_eq!(
            addr(from_env(gw, env(&[("https_proxy", "p2:8080")]))).as_deref(),
            Some("p2:8080")
        );
        assert_eq!(
            addr(from_env(
                gw,
                env(&[("HTTPS_PROXY", "a:1"), ("ALL_PROXY", "b:2")])
            ))
            .as_deref(),
            Some("a:1")
        );
        assert_eq!(
            addr(from_env(gw, env(&[("ALL_PROXY", "b:2")]))).as_deref(),
            Some("b:2")
        );
        // HTTP_PROXY is for plain HTTP: not for the gateway's TLS.
        assert!(from_env(gw, env(&[("HTTP_PROXY", "c:3")])).is_none());
        assert!(
            from_env(
                gw,
                env(&[("HTTPS_PROXY", "a:1"), ("NO_PROXY", "example.com")])
            )
            .is_none()
        );
        assert!(from_env(gw, env(&[("HTTPS_PROXY", "a:1"), ("no_proxy", "*")])).is_none());
        assert!(from_env(gw, env(&[("HTTPS_PROXY", "socks5://a:1")])).is_none());
        let found = from_env(gw, env(&[("HTTPS_PROXY", "http://u:p@a:1")])).unwrap();
        assert!(found.system && found.authorization.is_some());
    }

    #[test]
    fn windows_lists_pick_the_https_proxy() {
        let names = |t: &str| {
            parse_windows_list(t)
                .into_iter()
                .map(|p| p.address)
                .collect::<Vec<_>>()
        };
        assert_eq!(names("proxy:8080"), ["proxy:8080"]);
        assert_eq!(names("http=a:1;https=b:2;socks=c:3"), ["b:2"]);
        assert_eq!(names("http=a:1"), Vec::<String>::new());
        assert_eq!(names("a:1; b:2"), ["a:1", "b:2"]);
        assert_eq!(names("http://a:1"), ["a:1"]);
        // Credentials never come from these.
        assert!(parse_windows_list("u:p@a:1")[0].authorization.is_none());
    }

    #[test]
    fn scutil_output_is_read() {
        let gw = "agents.example.com:8444";
        let out = "<dictionary> {\n  ExceptionsList : <array> {\n    0 : *.local\n    1 : 169.254/16\n  }\n  ExcludeSimpleHostnames : 1\n  HTTPEnable : 0\n  HTTPSEnable : 1\n  HTTPSPort : 3128\n  HTTPSProxy : proxy.example.com\n  ProxyAutoConfigEnable : 0\n}\n";
        let found = parse_scutil(out, gw);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].address, "proxy.example.com:3128");
        assert_eq!(parse_scutil(out, "gw.local:8444"), none());
        assert!(
            parse_scutil(out, "gateway:8444").is_empty(),
            "simple names skip it"
        );
        assert_eq!(
            parse_scutil(&out.replace("HTTPSEnable : 1", "HTTPSEnable : 0"), gw),
            none()
        );
        assert_eq!(parse_scutil("<dictionary> {\n}\n", gw), none());
        assert_eq!(scutil_auto(out), (None, false));
        let pac = out.replace(
            "ProxyAutoConfigEnable : 0",
            "ProxyAutoConfigEnable : 1\n  ProxyAutoConfigURLString : http://wpad.corp/proxy.pac\n  ProxyAutoDiscoveryEnable : 1",
        );
        assert_eq!(
            scutil_auto(&pac),
            (Some("http://wpad.corp/proxy.pac".into()), true)
        );
        assert_eq!(
            scutil_auto(&pac.replace("ProxyAutoConfigEnable : 1", "ProxyAutoConfigEnable : 0")).0,
            None,
            "a URL that's switched off isn't used"
        );
    }

    #[test]
    fn a_switched_off_lookup_finds_nothing() {
        assert_eq!(
            system("agents.example.com:8444", &Lookup::default()),
            none()
        );
    }
}
