//! The GSSAPI calls, through the library loaded at run time. Every buffer
//! GSSAPI returns is copied and then released with `gss_release_buffer`;
//! the context and the target name are released on drop.
#![allow(unsafe_code)]

use std::ffi::{CStr, c_int, c_void};
use std::fmt;
use std::ptr;
use std::sync::OnceLock;

use crate::{Error, Mech};

type Status = u32;

#[repr(C)]
struct Buffer {
    length: usize,
    value: *mut c_void,
}

/// `gss_OID_desc`. Apple's headers pack it to 2 bytes on Intel.
#[cfg_attr(all(target_os = "macos", target_arch = "x86_64"), repr(C, packed(2)))]
#[cfg_attr(not(all(target_os = "macos", target_arch = "x86_64")), repr(C))]
struct Oid {
    length: u32,
    elements: *const c_void,
}

type Name = *mut c_void;
type Ctx = *mut c_void;

type ImportName = unsafe extern "C" fn(*mut Status, *const Buffer, *const Oid, *mut Name) -> Status;
type InitSecContext = unsafe extern "C" fn(
    *mut Status,
    *mut c_void, // cred: GSS_C_NO_CREDENTIAL
    *mut Ctx,
    Name,
    *const Oid,
    u32,           // req_flags
    u32,           // time_req
    *const c_void, // channel bindings: none
    *const Buffer,
    *mut *const Oid,
    *mut Buffer,
    *mut u32,
    *mut u32,
) -> Status;
type ReleaseBuffer = unsafe extern "C" fn(*mut Status, *mut Buffer) -> Status;
type DeleteSecContext = unsafe extern "C" fn(*mut Status, *mut Ctx, *mut Buffer) -> Status;
type ReleaseName = unsafe extern "C" fn(*mut Status, *mut Name) -> Status;
type DisplayStatus =
    unsafe extern "C" fn(*mut Status, Status, c_int, *const Oid, *mut u32, *mut Buffer) -> Status;

/// The functions, from a library that stays loaded for the process's life.
struct Lib {
    import_name: ImportName,
    init_sec_context: InitSecContext,
    release_buffer: ReleaseBuffer,
    delete_sec_context: DeleteSecContext,
    release_name: ReleaseName,
    display_status: DisplayStatus,
}

const GSS_S_COMPLETE: Status = 0;
const GSS_S_CONTINUE_NEEDED: Status = 1;
/// The calling and routine error bits of a major status.
const GSS_ERROR_MASK: Status = 0xffff_0000;
const GSS_C_MUTUAL_FLAG: u32 = 2;
const GSS_C_REPLAY_FLAG: u32 = 4;
const GSS_C_GSS_CODE: c_int = 1;
const GSS_C_MECH_CODE: c_int = 2;

/// 1.2.840.113554.1.2.1.4, `GSS_C_NT_HOSTBASED_SERVICE`.
static HOSTBASED_SERVICE: [u8; 10] = [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x12, 0x01, 0x02, 0x01, 0x04];
/// 1.3.6.1.5.5.2, SPNEGO.
static SPNEGO: [u8; 6] = [0x2b, 0x06, 0x01, 0x05, 0x05, 0x02];
/// 1.3.6.1.4.1.311.2.2.10, NTLMSSP.
static NTLMSSP: [u8; 10] = [0x2b, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x02, 0x02, 0x0a];

fn oid(bytes: &'static [u8]) -> Oid {
    Oid {
        length: u32::try_from(bytes.len()).unwrap_or(0),
        elements: bytes.as_ptr().cast(),
    }
}

#[cfg(target_os = "macos")]
const LIBRARIES: &[&CStr] = &[c"/System/Library/Frameworks/GSS.framework/GSS"];
#[cfg(not(target_os = "macos"))]
const LIBRARIES: &[&CStr] = &[
    c"libgssapi_krb5.so.2",
    c"libgssapi.so.3",
    c"libgssapi_krb5.so",
];

/// Looks up `name` in `handle`, as a function pointer of type `F`.
///
/// # Safety
///
/// `F` must be the C type of the function named `name`.
unsafe fn symbol<F: Copy>(handle: *mut c_void, name: &CStr) -> Option<F> {
    // SAFETY: `handle` is a live dlopen handle; `name` is NUL-terminated.
    let p = unsafe { libc::dlsym(handle, name.as_ptr()) };
    if p.is_null() {
        return None;
    }
    debug_assert_eq!(size_of::<F>(), size_of::<*mut c_void>());
    // SAFETY: the caller promises `F` is the symbol's function type, and a
    // function pointer has the size of a data pointer on the platforms the
    // agent runs on (asserted above).
    Some(unsafe { std::mem::transmute_copy::<*mut c_void, F>(&p) })
}

fn load() -> Option<Lib> {
    for name in LIBRARIES {
        // SAFETY: `name` is NUL-terminated. The handle is never closed, so
        // the functions stay valid for the process's life.
        let handle = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        if handle.is_null() {
            continue;
        }
        // Each type below matches the function's C prototype in RFC 2744.
        let lib = (|| {
            // SAFETY: `gss_import_name`'s type.
            let import_name = unsafe { symbol(handle, c"gss_import_name") }?;
            // SAFETY: `gss_init_sec_context`'s type.
            let init_sec_context = unsafe { symbol(handle, c"gss_init_sec_context") }?;
            // SAFETY: `gss_release_buffer`'s type.
            let release_buffer = unsafe { symbol(handle, c"gss_release_buffer") }?;
            // SAFETY: `gss_delete_sec_context`'s type.
            let delete_sec_context = unsafe { symbol(handle, c"gss_delete_sec_context") }?;
            // SAFETY: `gss_release_name`'s type.
            let release_name = unsafe { symbol(handle, c"gss_release_name") }?;
            // SAFETY: `gss_display_status`'s type.
            let display_status = unsafe { symbol(handle, c"gss_display_status") }?;
            Some(Lib {
                import_name,
                init_sec_context,
                release_buffer,
                delete_sec_context,
                release_name,
                display_status,
            })
        })();
        if lib.is_some() {
            return lib;
        }
    }
    None
}

fn lib() -> Option<&'static Lib> {
    static LIB: OnceLock<Option<Lib>> = OnceLock::new();
    LIB.get_or_init(load).as_ref()
}

/// Whether a GSSAPI library could be loaded.
pub fn available() -> bool {
    lib().is_some()
}

impl Lib {
    /// Copies a GSSAPI buffer, then releases it.
    fn take(&self, buffer: &mut Buffer) -> Vec<u8> {
        if buffer.value.is_null() {
            return Vec::new();
        }
        // SAFETY: GSSAPI wrote `length` bytes at `value`.
        let bytes = unsafe { std::slice::from_raw_parts(buffer.value.cast::<u8>(), buffer.length) }
            .to_vec();
        let mut minor = 0;
        // SAFETY: a buffer GSSAPI allocated, released once, after the copy.
        let _ = unsafe { (self.release_buffer)(&raw mut minor, buffer) };
        buffer.value = ptr::null_mut();
        buffer.length = 0;
        bytes
    }

    /// What a status means, in GSSAPI's words.
    fn describe(&self, major: Status, minor: Status, mech: &Oid) -> String {
        let mut parts = Vec::new();
        for (code, kind) in [(major, GSS_C_GSS_CODE), (minor, GSS_C_MECH_CODE)] {
            if code == 0 {
                continue;
            }
            let mut context = 0u32;
            // At most a few messages per status.
            for _ in 0..4 {
                let mut out = Buffer {
                    length: 0,
                    value: ptr::null_mut(),
                };
                let mut m = 0;
                // SAFETY: plain values in, a buffer out that `take` releases.
                let done = unsafe {
                    (self.display_status)(
                        &raw mut m,
                        code,
                        kind,
                        mech,
                        &raw mut context,
                        &raw mut out,
                    )
                };
                let text = self.take(&mut out);
                if done & GSS_ERROR_MASK != 0 {
                    break;
                }
                let text = String::from_utf8_lossy(&text).trim().to_owned();
                if !text.is_empty() {
                    parts.push(text);
                }
                if context == 0 {
                    break;
                }
            }
        }
        if parts.is_empty() {
            format!("major {major:#x}, minor {minor:#x}")
        } else {
            parts.join("; ")
        }
    }
}

/// One authentication exchange with one proxy, on one connection.
pub struct Context {
    lib: &'static Lib,
    mech: Mech,
    name: Name,
    handle: Ctx,
}

impl fmt::Debug for Context {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Context")
            .field("mech", &self.mech)
            .field("started", &!self.handle.is_null())
            .finish_non_exhaustive()
    }
}

// SAFETY: the name and context are owned by this value alone, and GSSAPI
// lets a context be used from any thread, one call at a time, which `&mut
// self` ensures.
unsafe impl Send for Context {}

impl Context {
    /// Starts an exchange with the proxy at `proxy_host` (its service name
    /// is `HTTP@<host>`).
    pub fn new(mech: Mech, proxy_host: &str) -> Result<Self, Error> {
        let lib = lib().ok_or_else(|| Error {
            doing: "loading GSSAPI",
            message: "no GSSAPI library (install MIT Kerberos or Heimdal)".into(),
        })?;
        let service = format!("HTTP@{proxy_host}");
        let input = Buffer {
            length: service.len(),
            value: service.as_ptr().cast_mut().cast(),
        };
        let name_type = oid(&HOSTBASED_SERVICE);
        let mut name: Name = ptr::null_mut();
        let mut minor = 0;
        // SAFETY: `input` points at `service`, which outlives the call;
        // `name_type` is a valid OID; `name` is a place to write.
        let major = unsafe {
            (lib.import_name)(
                &raw mut minor,
                &raw const input,
                &raw const name_type,
                &raw mut name,
            )
        };
        if major & GSS_ERROR_MASK != 0 {
            return Err(Error {
                doing: "gss_import_name",
                message: lib.describe(major, minor, &oid(&[])),
            });
        }
        Ok(Self {
            lib,
            mech,
            name,
            handle: ptr::null_mut(),
        })
    }

    /// The next token to send, given the proxy's last one (none at first).
    pub fn step(&mut self, input: Option<&[u8]>) -> Result<Vec<u8>, Error> {
        let mech = oid(match self.mech {
            Mech::Spnego => &SPNEGO,
            Mech::Ntlm => &NTLMSSP,
        });
        let input = input.map(|i| Buffer {
            length: i.len(),
            value: i.as_ptr().cast_mut().cast(),
        });
        let mut output = Buffer {
            length: 0,
            value: ptr::null_mut(),
        };
        let mut minor = 0;
        let (mut flags, mut time) = (0u32, 0u32);
        // SAFETY: the name is ours and live; `handle` is null at first and
        // our live context after; `mech` is a valid OID; `input`, when set,
        // points at the caller's bytes, which outlive the call; `output`
        // is released by `take` below.
        let major = unsafe {
            (self.lib.init_sec_context)(
                &raw mut minor,
                ptr::null_mut(),
                &raw mut self.handle,
                self.name,
                &raw const mech,
                GSS_C_MUTUAL_FLAG | GSS_C_REPLAY_FLAG,
                0,
                ptr::null(),
                input.as_ref().map_or(ptr::null(), ptr::from_ref),
                ptr::null_mut(),
                &raw mut output,
                &raw mut flags,
                &raw mut time,
            )
        };
        let token = self.lib.take(&mut output);
        if major & GSS_ERROR_MASK != 0 {
            return Err(Error {
                doing: "gss_init_sec_context",
                message: self.lib.describe(major, minor, &mech),
            });
        }
        debug_assert!(major == GSS_S_COMPLETE || major == GSS_S_CONTINUE_NEEDED);
        Ok(token)
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        let mut minor = 0;
        if !self.handle.is_null() {
            // SAFETY: our live context, deleted once; no output token.
            let _ = unsafe {
                (self.lib.delete_sec_context)(&raw mut minor, &raw mut self.handle, ptr::null_mut())
            };
        }
        // SAFETY: our live name, released once.
        let _ = unsafe { (self.lib.release_name)(&raw mut minor, &raw mut self.name) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Without Kerberos credentials (none in a test), the first leg fails
    /// with GSSAPI's own explanation rather than crashing; where no GSSAPI
    /// library is installed, making a context says so.
    #[test]
    fn without_credentials_gssapi_says_why() {
        match Context::new(Mech::Spnego, "proxy.example.invalid") {
            Ok(mut ctx) => {
                let err = ctx.step(None).unwrap_err();
                assert_eq!(err.doing, "gss_init_sec_context");
                assert_ne!(err.message, "");
                eprintln!("{err}");
                assert!(available());
            }
            Err(e) => {
                assert_eq!(e.doing, "loading GSSAPI");
                assert!(!available());
            }
        }
    }

    /// With a Kerberos ticket (a test realm: `kinit` into `KRB5CCNAME`,
    /// with `HTTP/<host>` in the KDC), the first token is SPNEGO's
    /// `NegTokenInit` around a Kerberos AP-REQ. Run by hand:
    /// `HUXLEY_GSS_TEST_HOST=proxy.test cargo test -p huxley-agent-gss -- --ignored`.
    #[test]
    #[ignore = "needs a Kerberos realm and a ticket"]
    fn with_a_ticket_the_first_token_is_spnego() {
        let host = std::env::var("HUXLEY_GSS_TEST_HOST").unwrap();
        let mut ctx = Context::new(Mech::Spnego, &host).unwrap();
        let token = ctx.step(None).unwrap();
        // [APPLICATION 0] InitialContextToken, then the SPNEGO OID.
        assert_eq!(token[0], 0x60, "{token:02x?}");
        assert!(token.windows(SPNEGO.len()).any(|w| w == SPNEGO));
        assert!(
            token.len() > 200,
            "a ticket is in it: {} bytes",
            token.len()
        );
    }

    type AcceptSecContext = unsafe extern "C" fn(
        *mut Status,
        *mut Ctx,
        *mut c_void, // acceptor cred: default (KRB5_KTNAME)
        *const Buffer,
        *const c_void, // channel bindings: none
        *mut Name,
        *mut *const Oid,
        *mut Buffer,
        *mut u32,
        *mut u32,
        *mut c_void, // delegated cred: not wanted
    ) -> Status;

    /// The whole exchange against GSSAPI's own acceptor, as a proxy would
    /// run it (with `KRB5_KTNAME` naming the `HTTP/<host>` keytab): the
    /// first token is accepted, and the acceptor's answer (mutual
    /// authentication) completes the agent's side.
    #[test]
    #[ignore = "needs a Kerberos realm, a ticket and the service's keytab"]
    fn a_proxy_accepts_the_token() {
        let host = std::env::var("HUXLEY_GSS_TEST_HOST").unwrap();
        let lib = lib().unwrap();
        let mut ctx = Context::new(Mech::Spnego, &host).unwrap();
        let token = ctx.step(None).unwrap();
        let handle = {
            // SAFETY: a library name, NUL-terminated; never closed.
            let h = unsafe { libc::dlopen(LIBRARIES[0].as_ptr(), libc::RTLD_NOW) };
            assert!(!h.is_null());
            h
        };
        // SAFETY: `gss_accept_sec_context`'s type, from RFC 2744.
        let accept: AcceptSecContext =
            unsafe { symbol(handle, c"gss_accept_sec_context") }.unwrap();
        let mut acceptor: Ctx = ptr::null_mut();
        let input = Buffer {
            length: token.len(),
            value: token.as_ptr().cast_mut().cast(),
        };
        let mut output = Buffer {
            length: 0,
            value: ptr::null_mut(),
        };
        let (mut minor, mut flags, mut time) = (0, 0, 0);
        // SAFETY: plain values and places to write; the output is taken
        // below.
        let major = unsafe {
            accept(
                &raw mut minor,
                &raw mut acceptor,
                ptr::null_mut(),
                &raw const input,
                ptr::null(),
                ptr::null_mut(),
                ptr::null_mut(),
                &raw mut output,
                &raw mut flags,
                &raw mut time,
                ptr::null_mut(),
            )
        };
        let answer = lib.take(&mut output);
        assert_eq!(
            major & GSS_ERROR_MASK,
            0,
            "{}",
            lib.describe(major, minor, &oid(&SPNEGO))
        );
        assert_ne!(answer, Vec::<u8>::new(), "mutual authentication answers");
        // The proxy's answer completes the agent's side.
        assert_eq!(ctx.step(Some(&answer)).unwrap(), Vec::<u8>::new());
        let mut m = 0;
        // SAFETY: the acceptor's live context, deleted once.
        let _ = unsafe { (lib.delete_sec_context)(&raw mut m, &raw mut acceptor, ptr::null_mut()) };
    }
}
