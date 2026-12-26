//! The GSSAPI calls, through the library loaded at run time. Every buffer
//! GSSAPI returns is copied and then released with `gss_release_buffer`;
//! the context, the target name and credentials are released on drop.
#![allow(unsafe_code)]

use std::ffi::{CStr, c_int, c_void};
use std::fmt;
use std::ptr;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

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

/// `gss_OID_set_desc`, packed like [`Oid`].
#[cfg_attr(all(target_os = "macos", target_arch = "x86_64"), repr(C, packed(2)))]
#[cfg_attr(not(all(target_os = "macos", target_arch = "x86_64")), repr(C))]
struct OidSet {
    count: usize,
    elements: *const Oid,
}

type Name = *mut c_void;
type Ctx = *mut c_void;
type Cred = *mut c_void;

type ImportName = unsafe extern "C" fn(*mut Status, *const Buffer, *const Oid, *mut Name) -> Status;
type InitSecContext = unsafe extern "C" fn(
    *mut Status,
    Cred, // GSS_C_NO_CREDENTIAL (null) for the defaults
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
/// `gss_acquire_cred_with_password`, an extension in MIT Kerberos
/// (`gssapi_ext.h`) and Heimdal.
type AcquireCredWithPassword = unsafe extern "C" fn(
    *mut Status,
    Name,
    *const Buffer,
    u32,              // time_req: the default
    *const OidSet,    // desired_mechs
    c_int,            // cred_usage: GSS_C_INITIATE
    *mut Cred,        // output_cred_handle
    *mut *mut c_void, // actual_mechs: not wanted (null)
    *mut u32,         // time_rec
) -> Status;
type ReleaseCred = unsafe extern "C" fn(*mut Status, *mut Cred) -> Status;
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
    /// Both or neither: Kerberos with a password (sc-320).
    password: Option<(AcquireCredWithPassword, ReleaseCred)>,
}

const GSS_S_COMPLETE: Status = 0;
const GSS_S_CONTINUE_NEEDED: Status = 1;
/// The calling and routine error bits of a major status.
const GSS_ERROR_MASK: Status = 0xffff_0000;
const GSS_C_MUTUAL_FLAG: u32 = 2;
const GSS_C_REPLAY_FLAG: u32 = 4;
const GSS_C_GSS_CODE: c_int = 1;
const GSS_C_MECH_CODE: c_int = 2;
const GSS_C_INITIATE: c_int = 1;
const GSS_C_INDEFINITE: u32 = u32::MAX;
/// The routine errors meaning "not this mechanism".
const GSS_S_BAD_MECH: Status = 1 << 16;
const GSS_S_UNAVAILABLE: Status = 16 << 16;
const GSS_ROUTINE_ERROR_MASK: Status = 0x00ff_0000;

/// 1.2.840.113554.1.2.1.4, `GSS_C_NT_HOSTBASED_SERVICE`.
static HOSTBASED_SERVICE: [u8; 10] = [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x12, 0x01, 0x02, 0x01, 0x04];
/// 1.2.840.113554.1.2.1.1, `GSS_C_NT_USER_NAME`.
static USER_NAME: [u8; 10] = [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x12, 0x01, 0x02, 0x01, 0x01];
/// 1.2.840.113554.1.2.2, Kerberos 5.
static KRB5: [u8; 9] = [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x12, 0x01, 0x02, 0x02];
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
            // SAFETY: `gss_acquire_cred_with_password`'s type, from MIT's
            // `gssapi_ext.h` (Heimdal's is the same).
            let acquire = unsafe { symbol(handle, c"gss_acquire_cred_with_password") };
            // SAFETY: `gss_release_cred`'s type.
            let release_cred = unsafe { symbol(handle, c"gss_release_cred") };
            Some(Lib {
                import_name,
                init_sec_context,
                release_buffer,
                delete_sec_context,
                release_name,
                display_status,
                password: acquire.zip(release_cred),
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

/// Whether the library can get Kerberos credentials from a password
/// ([`Credentials::with_password`]).
pub fn password_supported() -> bool {
    lib().is_some_and(|l| l.password.is_some())
}

impl Lib {
    /// Imports `text` as a name of type `name_type`.
    fn import(
        &self,
        text: &str,
        name_type: &'static [u8],
        doing: &'static str,
    ) -> Result<Name, Error> {
        let input = Buffer {
            length: text.len(),
            value: text.as_ptr().cast_mut().cast(),
        };
        let name_type = oid(name_type);
        let mut name: Name = ptr::null_mut();
        let mut minor = 0;
        // SAFETY: `input` points at `text`, which outlives the call;
        // `name_type` is a valid OID; `name` is a place to write.
        let major = unsafe {
            (self.import_name)(
                &raw mut minor,
                &raw const input,
                &raw const name_type,
                &raw mut name,
            )
        };
        if major & GSS_ERROR_MASK != 0 {
            return Err(Error {
                doing,
                message: self.describe(major, minor, &oid(&[])),
            });
        }
        Ok(name)
    }

    fn drop_name(&self, mut name: Name) {
        let mut minor = 0;
        // SAFETY: a live name from `import`, released once.
        let _ = unsafe { (self.release_name)(&raw mut minor, &raw mut name) };
    }
}

/// Kerberos credentials got with a password (sc-320): GSSAPI asks the KDC
/// for a ticket-granting ticket and keeps it with this handle (MIT Kerberos
/// puts it in a private in-memory credential cache, not the default one).
/// Shared by the contexts that use it; released on drop.
pub struct Credentials {
    release: ReleaseCred,
    handle: Cred,
}

impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Credentials").finish_non_exhaustive()
    }
}

// SAFETY: the handle is owned by this value alone (shared through `Arc`,
// released once on drop). MIT Kerberos and Heimdal lock a credential
// internally, so contexts on several threads may use it at once.
unsafe impl Send for Credentials {}
// SAFETY: as above: GSSAPI calls that take the handle only read it, under
// the library's own lock.
unsafe impl Sync for Credentials {}

impl Credentials {
    /// Gets credentials for `principal` (`user@REALM`, or `user` in the
    /// default realm) with `password`, for SPNEGO (Kerberos inside). With
    /// them, how long they last, when GSSAPI says. This asks the KDC, so it
    /// blocks; a wrong password is a failed login for the account.
    pub fn with_password(
        principal: &str,
        password: &[u8],
    ) -> Result<(Self, Option<Duration>), Error> {
        let lib = lib().ok_or_else(|| Error {
            doing: "loading GSSAPI",
            message: "no GSSAPI library (install MIT Kerberos or Heimdal)".into(),
        })?;
        let (acquire, release) = lib.password.ok_or_else(|| Error {
            doing: "gss_acquire_cred_with_password",
            message: "this GSSAPI library can't use a password".into(),
        })?;
        let name = lib.import(principal, &USER_NAME, "gss_import_name (user)")?;
        let secret = Buffer {
            length: password.len(),
            value: password.as_ptr().cast_mut().cast(),
        };
        // SPNEGO first: MIT's SPNEGO only uses a credential acquired for it.
        // Heimdal's may not acquire one, but uses Kerberos credentials
        // under SPNEGO, so on "not this mechanism" try Kerberos itself.
        let mut result = Err(Error {
            doing: "gss_acquire_cred_with_password",
            message: String::new(),
        });
        for mech in [&SPNEGO[..], &KRB5[..]] {
            let mech_oid = oid(mech);
            let mechs = OidSet {
                count: 1,
                elements: &raw const mech_oid,
            };
            let mut handle: Cred = ptr::null_mut();
            let (mut minor, mut time) = (0, 0u32);
            // SAFETY: `name` is live; `secret` points at `password`, and
            // `mechs` at `mech_oid`, both outliving the call; `handle` and
            // `time` are places to write; no actual mechanisms wanted.
            let major = unsafe {
                acquire(
                    &raw mut minor,
                    name,
                    &raw const secret,
                    0,
                    &raw const mechs,
                    GSS_C_INITIATE,
                    &raw mut handle,
                    ptr::null_mut(),
                    &raw mut time,
                )
            };
            if major & GSS_ERROR_MASK == 0 {
                let lasts = (time != 0 && time != GSS_C_INDEFINITE)
                    .then(|| Duration::from_secs(u64::from(time)));
                result = Ok((Self { release, handle }, lasts));
                break;
            }
            result = Err(Error {
                doing: "gss_acquire_cred_with_password",
                message: lib.describe(major, minor, &mech_oid),
            });
            let routine = major & GSS_ROUTINE_ERROR_MASK;
            if routine != GSS_S_BAD_MECH && routine != GSS_S_UNAVAILABLE {
                break;
            }
        }
        lib.drop_name(name);
        result
    }
}

impl Drop for Credentials {
    fn drop(&mut self) {
        let mut minor = 0;
        // SAFETY: our live credential, released once.
        let _ = unsafe { (self.release)(&raw mut minor, &raw mut self.handle) };
    }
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
    /// `None`: GSSAPI's default credentials.
    credentials: Option<Arc<Credentials>>,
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
    /// is `HTTP@<host>`), with GSSAPI's default credentials.
    pub fn new(mech: Mech, proxy_host: &str) -> Result<Self, Error> {
        Self::with_credentials(mech, proxy_host, None)
    }

    /// Like [`Context::new`], with `credentials` instead of the defaults
    /// when given.
    pub fn with_credentials(
        mech: Mech,
        proxy_host: &str,
        credentials: Option<Arc<Credentials>>,
    ) -> Result<Self, Error> {
        let lib = lib().ok_or_else(|| Error {
            doing: "loading GSSAPI",
            message: "no GSSAPI library (install MIT Kerberos or Heimdal)".into(),
        })?;
        let name = lib.import(
            &format!("HTTP@{proxy_host}"),
            &HOSTBASED_SERVICE,
            "gss_import_name",
        )?;
        Ok(Self {
            lib,
            mech,
            name,
            handle: ptr::null_mut(),
            credentials,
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
        let cred = self
            .credentials
            .as_ref()
            .map_or(ptr::null_mut(), |c| c.handle);
        // SAFETY: the name is ours and live; `cred` is null (the defaults)
        // or a live credential `self` holds a reference to; `handle` is
        // null at first and our live context after; `mech` is a valid OID;
        // `input`, when set, points at the caller's bytes, which outlive
        // the call; `output` is released by `take` below.
        let major = unsafe {
            (self.lib.init_sec_context)(
                &raw mut minor,
                cred,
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
        self.lib.drop_name(self.name);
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

    /// GSSAPI's own acceptor, as a proxy would run it (with `KRB5_KTNAME`
    /// naming the `HTTP/<host>` keytab): accepts `token` and returns its
    /// answer (mutual authentication).
    fn accept(token: &[u8]) -> Vec<u8> {
        let lib = lib().unwrap();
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
        let mut m = 0;
        // SAFETY: the acceptor's live context, deleted once.
        let _ = unsafe { (lib.delete_sec_context)(&raw mut m, &raw mut acceptor, ptr::null_mut()) };
        answer
    }

    /// The whole exchange against GSSAPI's own acceptor: the first token is
    /// accepted, and the acceptor's answer completes the agent's side.
    #[test]
    #[ignore = "needs a Kerberos realm, a ticket and the service's keytab"]
    fn a_proxy_accepts_the_token() {
        let host = std::env::var("HUXLEY_GSS_TEST_HOST").unwrap();
        let mut ctx = Context::new(Mech::Spnego, &host).unwrap();
        let answer = accept(&ctx.step(None).unwrap());
        assert_ne!(answer, Vec::<u8>::new(), "mutual authentication answers");
        // The proxy's answer completes the agent's side.
        assert_eq!(ctx.step(Some(&answer)).unwrap(), Vec::<u8>::new());
    }

    /// Kerberos with a password (sc-320): a ticket from the KDC, not from
    /// any credential cache, that the proxy accepts; the default cache
    /// (`KRB5CCNAME`) is left alone, and a wrong password is refused. Run
    /// by hand with a realm that has `HUXLEY_GSS_TEST_USER` (password
    /// `HUXLEY_GSS_TEST_PASSWORD`), `KRB5_KTNAME` naming the service's
    /// keytab and `KRB5CCNAME=FILE:<a path that doesn't exist>`:
    /// `cargo test -p huxley-agent-gss -- --ignored with_a_password`.
    #[test]
    #[ignore = "needs a Kerberos realm with a user and the service's keytab"]
    fn with_a_password_the_proxy_accepts_the_token() {
        let host = std::env::var("HUXLEY_GSS_TEST_HOST").unwrap();
        let user = std::env::var("HUXLEY_GSS_TEST_USER").unwrap();
        let password = std::env::var("HUXLEY_GSS_TEST_PASSWORD").unwrap();
        let cache = std::env::var("KRB5CCNAME").unwrap();
        assert!(password_supported());

        let wrong = Credentials::with_password(&user, b"not the password").unwrap_err();
        assert_eq!(wrong.doing, "gss_acquire_cred_with_password");
        eprintln!("{wrong}");

        let (credentials, lasts) = Credentials::with_password(&user, password.as_bytes()).unwrap();
        assert!(lasts.is_some_and(|d| d.as_secs() > 60), "{lasts:?}");
        let credentials = Arc::new(credentials);
        for _ in 0..2 {
            let mut ctx =
                Context::with_credentials(Mech::Spnego, &host, Some(credentials.clone())).unwrap();
            let answer = accept(&ctx.step(None).unwrap());
            assert_eq!(ctx.step(Some(&answer)).unwrap(), Vec::<u8>::new());
        }
        if let Some(path) = cache.strip_prefix("FILE:") {
            assert!(
                !std::path::Path::new(path).exists(),
                "the ticket stays out of the default cache"
            );
        }
    }
}
