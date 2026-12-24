//! CFNetwork's PAC evaluation: `CFNetworkExecuteProxyAutoConfigurationScript`
//! on this thread's run loop, in a private mode, until it answers or the
//! deadline passes. Run it in a process of its own (the caller does): a
//! script's JavaScript can loop forever, which the deadline can't stop.
#![allow(unsafe_code)]

use std::cell::RefCell;
use std::ffi::c_void;
use std::time::{Duration, Instant};

use core_foundation::array::CFArray;
use core_foundation::base::{CFType, TCFType};
use core_foundation::dictionary::CFDictionary;
use core_foundation::error::CFError;
use core_foundation::number::CFNumber;
use core_foundation::runloop::{CFRunLoop, CFRunLoopRunResult, CFRunLoopSource};
use core_foundation::string::CFString;
use core_foundation::url::CFURL;
use core_foundation_sys::array::CFArrayRef;
use core_foundation_sys::base::{CFIndex, kCFAllocatorDefault};
use core_foundation_sys::dictionary::CFDictionaryRef;
use core_foundation_sys::error::CFErrorRef;
use core_foundation_sys::runloop::{CFRunLoopSourceInvalidate, CFRunLoopSourceRef};
use core_foundation_sys::string::CFStringRef;
use core_foundation_sys::url::{CFURLCreateWithString, CFURLRef};

use crate::{Entry, Error};

/// `CFProxyAutoConfigurationResultCallback`.
type ResultCallback = extern "C" fn(client: *mut c_void, proxies: CFArrayRef, error: CFErrorRef);

/// `CFStreamClientContext`.
#[repr(C)]
struct StreamClientContext {
    version: CFIndex,
    info: *mut c_void,
    retain: Option<extern "C" fn(*mut c_void) -> *mut c_void>,
    release: Option<extern "C" fn(*mut c_void)>,
    copy_description: Option<extern "C" fn(*mut c_void) -> CFStringRef>,
}

#[link(name = "CFNetwork", kind = "framework")]
unsafe extern "C" {
    static kCFProxyTypeKey: CFStringRef;
    static kCFProxyHostNameKey: CFStringRef;
    static kCFProxyPortNumberKey: CFStringRef;
    static kCFProxyTypeNone: CFStringRef;
    static kCFProxyTypeHTTP: CFStringRef;
    static kCFProxyTypeHTTPS: CFStringRef;
    static kCFProxyTypeSOCKS: CFStringRef;

    fn CFNetworkCopyProxiesForURL(url: CFURLRef, proxy_settings: CFDictionaryRef) -> CFArrayRef;
    fn CFNetworkExecuteProxyAutoConfigurationScript(
        script: CFStringRef,
        target_url: CFURLRef,
        callback: ResultCallback,
        client_context: *mut StreamClientContext,
    ) -> CFRunLoopSourceRef;
}

/// What the callback hands back.
type Outcome = RefCell<Option<Result<CFArray, String>>>;

extern "C" fn finished(client: *mut c_void, proxies: CFArrayRef, error: CFErrorRef) {
    // SAFETY: `client` is the `Outcome` that `evaluate` put in the context;
    // it outlives the run loop this is called from, on `evaluate`'s thread.
    let outcome = unsafe { &*client.cast_const().cast::<Outcome>() };
    let result = if !error.is_null() {
        // SAFETY: a live CFError for the length of the call; the get rule
        // retains it.
        let error = unsafe { CFError::wrap_under_get_rule(error) };
        Err(error.description().to_string())
    } else if proxies.is_null() {
        Err("CFNetwork gave no answer".to_owned())
    } else {
        // SAFETY: a live CFArray for the length of the call; the get rule
        // retains it.
        Ok(unsafe { CFArray::wrap_under_get_rule(proxies) })
    };
    *outcome.borrow_mut() = Some(result);
    CFRunLoop::get_current().stop();
}

/// One of CFNetwork's constant strings.
fn constant(s: CFStringRef) -> CFString {
    // SAFETY: CFNetwork's `kCFProxy…` constants are static CFStrings that
    // live as long as the process; the get rule retains them anyway.
    unsafe { CFString::wrap_under_get_rule(s) }
}

/// The proxies `script` gives for `url`, in order. `timeout` bounds the
/// wait for CFNetwork, not a script that never returns.
pub fn evaluate(script: &str, url: &str, timeout: Duration) -> Result<Vec<Entry>, Error> {
    let script = CFString::new(script);
    let url_string = CFString::new(url);
    // SAFETY: a live CFString; no base URL. Returns +1, or null.
    let target = unsafe {
        CFURLCreateWithString(
            kCFAllocatorDefault,
            url_string.as_concrete_TypeRef(),
            std::ptr::null(),
        )
    };
    if target.is_null() {
        return Err(Error(format!("{url} isn't a URL")));
    }
    // SAFETY: created just above, so ours to release.
    let target = unsafe { CFURL::wrap_under_create_rule(target) };

    // As Chromium does (rdar://5530166): this call sets up state inside
    // CFNetwork that the PAC evaluation needs.
    let empty = CFDictionary::<CFString, CFType>::from_CFType_pairs(&[]);
    // SAFETY: a live URL and dictionary. Returns +1, or null.
    let warm = unsafe {
        CFNetworkCopyProxiesForURL(target.as_concrete_TypeRef(), empty.as_concrete_TypeRef())
    };
    if !warm.is_null() {
        // SAFETY: a copy, so ours to release.
        drop(unsafe { CFArray::<*const c_void>::wrap_under_create_rule(warm) });
    }

    let outcome: Outcome = RefCell::new(None);
    let mut context = StreamClientContext {
        version: 0,
        info: (&raw const outcome).cast_mut().cast(),
        retain: None,
        release: None,
        copy_description: None,
    };
    // SAFETY: a live script, URL and context; `outcome` (the context's
    // info) outlives the run loop below, and the source is invalidated
    // before it goes, so the callback can't fire later.
    let source = unsafe {
        CFNetworkExecuteProxyAutoConfigurationScript(
            script.as_concrete_TypeRef(),
            target.as_concrete_TypeRef(),
            finished,
            &raw mut context,
        )
    };
    if source.is_null() {
        return Err(Error("CFNetwork wouldn't evaluate the script".into()));
    }
    // SAFETY: the source is returned +1 despite the function's name (as
    // Chromium notes), so ours to release.
    let source = unsafe { CFRunLoopSource::wrap_under_create_rule(source) };

    let mode = CFString::from_static_string("com.usehuxley.agent.pac");
    let run_loop = CFRunLoop::get_current();
    run_loop.add_source(&source, mode.as_concrete_TypeRef());
    let deadline = Instant::now() + timeout;
    while outcome.borrow().is_none() {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero()
            || CFRunLoop::run_in_mode(mode.as_concrete_TypeRef(), left, false)
                == CFRunLoopRunResult::Finished
        {
            break;
        }
    }
    run_loop.remove_source(&source, mode.as_concrete_TypeRef());
    // SAFETY: a live source; once invalidated it never calls back.
    unsafe { CFRunLoopSourceInvalidate(source.as_concrete_TypeRef()) };

    match outcome.into_inner() {
        Some(Ok(list)) => Ok(entries(&list)),
        Some(Err(e)) => Err(Error(format!("the PAC script failed: {e}"))),
        None => Err(Error(format!(
            "the PAC script didn't answer within {}s",
            timeout.as_secs()
        ))),
    }
}

fn entries(list: &CFArray) -> Vec<Entry> {
    list.iter()
        .filter_map(|item| {
            // SAFETY: an element of a live array; the get rule retains it.
            let item = unsafe { CFType::wrap_under_get_rule(*item) };
            item.downcast::<CFDictionary>().and_then(|d| entry(&d))
        })
        .collect()
}

fn entry(d: &CFDictionary) -> Option<Entry> {
    let get = |key: CFStringRef| {
        let key = constant(key);
        d.find(key.as_concrete_TypeRef().cast::<c_void>()).map(|v| {
            // SAFETY: a value of a live dictionary; the get rule retains it.
            unsafe { CFType::wrap_under_get_rule(*v) }
        })
    };
    // SAFETY: reading a CFNetwork constant (an immutable static pointer).
    let kind = get(unsafe { kCFProxyTypeKey })?.downcast::<CFString>()?;
    // SAFETY: as above.
    if kind == constant(unsafe { kCFProxyTypeNone }) {
        return Some(Entry::Direct);
    }
    let address = || {
        // SAFETY: as above.
        let host = get(unsafe { kCFProxyHostNameKey })?
            .downcast::<CFString>()?
            .to_string();
        // SAFETY: as above.
        let port = get(unsafe { kCFProxyPortNumberKey })?
            .downcast::<CFNumber>()?
            .to_i64()
            .and_then(|p| u16::try_from(p).ok())?;
        Some(if host.contains(':') && !host.starts_with('[') {
            format!("[{host}]:{port}")
        } else {
            format!("{host}:{port}")
        })
    };
    // SAFETY: as above.
    let http = constant(unsafe { kCFProxyTypeHTTP });
    // SAFETY: as above.
    let https = constant(unsafe { kCFProxyTypeHTTPS });
    // SAFETY: as above.
    let socks = constant(unsafe { kCFProxyTypeSOCKS });
    // CFNetwork's "HTTPS" means "the proxy for https:// URLs": still a
    // plain HTTP proxy that takes CONNECT.
    if kind == http || kind == https {
        address().map(Entry::Proxy)
    } else if kind == socks {
        address().map(Entry::Socks)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "https://agents.example.com:8444/";

    fn eval(script: &str) -> Result<Vec<Entry>, Error> {
        evaluate(script, URL, Duration::from_secs(10))
    }

    #[test]
    fn a_pac_script_is_evaluated() {
        let script = r#"
            function FindProxyForURL(url, host) {
                if (shExpMatch(host, "*.example.com"))
                    return "PROXY proxy.corp:3128; SOCKS socks.corp:1080; DIRECT";
                return "DIRECT";
            }"#;
        assert_eq!(
            eval(script).unwrap(),
            vec![
                Entry::Proxy("proxy.corp:3128".into()),
                Entry::Socks("socks.corp:1080".into()),
                Entry::Direct,
            ]
        );
        let direct = r#"function FindProxyForURL(url, host) { return "DIRECT"; }"#;
        assert_eq!(eval(direct).unwrap(), vec![Entry::Direct]);
        let https = r#"function FindProxyForURL(url, host) { return "HTTPS secure.corp:443"; }"#;
        assert_eq!(
            eval(https).unwrap(),
            vec![Entry::Proxy("secure.corp:443".into())]
        );
    }

    #[test]
    fn a_broken_script_names_no_proxy_and_returns() {
        for script in [
            "this isn't JavaScript {",
            r#"function FindProxyForURL(url, host) { throw "no"; }"#,
            r#"function FindProxyForURL(url, host) { return "NONSENSE x"; }"#,
        ] {
            let found = eval(script);
            eprintln!("{script:?} -> {found:?}");
            assert!(
                found.is_err() || found.unwrap().iter().all(|e| *e == Entry::Direct),
                "{script:?}"
            );
        }
    }
}
