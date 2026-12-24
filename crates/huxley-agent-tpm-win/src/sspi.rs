//! Negotiate (Kerberos, falling back to NTLM) and NTLM proxy
//! authentication through SSPI (sc-288): the tokens for a proxy's
//! `Proxy-Authenticate` challenges. Without a username, the credentials are
//! the service's own (for `NT SERVICE\HuxleyAgentNet` on a domain-joined
//! machine, the computer account). Every buffer SSPI allocates is copied and
//! freed with `FreeContextBuffer`; the context and the credentials handle
//! are freed on drop.
#![allow(unsafe_code)]

use std::ptr;

use windows_sys::Win32::Foundation::{SEC_E_OK, SEC_I_CONTINUE_NEEDED};
use windows_sys::Win32::Security::Authentication::Identity::{
    AcquireCredentialsHandleW, DeleteSecurityContext, FreeContextBuffer, FreeCredentialsHandle,
    ISC_REQ_ALLOCATE_MEMORY, ISC_REQ_CONNECTION, ISC_REQ_MUTUAL_AUTH, InitializeSecurityContextW,
    SECBUFFER_TOKEN, SECBUFFER_VERSION, SECPKG_CRED_OUTBOUND, SECURITY_NATIVE_DREP, SecBuffer,
    SecBufferDesc,
};
use windows_sys::Win32::Security::Credentials::SecHandle;
use windows_sys::Win32::System::Rpc::{SEC_WINNT_AUTH_IDENTITY_UNICODE, SEC_WINNT_AUTH_IDENTITY_W};

use crate::Error;

/// A NUL-terminated UTF-16 string.
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn check(doing: &'static str, code: i32) -> Result<i32, Error> {
    if code < 0 {
        Err(Error { doing, code })
    } else {
        Ok(code)
    }
}

/// An account to authenticate as, instead of the service's own:
/// `DOMAIN\user` or `user@domain`.
pub struct Identity<'a> {
    pub username: &'a str,
    pub password: &'a str,
}

impl std::fmt::Debug for Identity<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Identity")
            .field("username", &self.username)
            .finish_non_exhaustive()
    }
}

/// One authentication exchange with one proxy, on one connection.
pub struct Context {
    credentials: SecHandle,
    handle: Option<SecHandle>,
    /// `HTTP/<proxy host>`, NUL-terminated.
    target: Vec<u16>,
}

// SAFETY: the handles are plain values owned by this context alone; SSPI
// lets a context be used from any thread, one call at a time, which `&mut
// self` ensures.
unsafe impl Send for Context {}

impl std::fmt::Debug for Context {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Context")
            .field("started", &self.handle.is_some())
            .finish_non_exhaustive()
    }
}

impl Context {
    /// Starts an exchange for `package` (`Negotiate` or `NTLM`) with the
    /// proxy at `proxy_host`, as `identity` or the service's own account.
    pub fn new(
        package: &str,
        proxy_host: &str,
        identity: Option<&Identity<'_>>,
    ) -> Result<Self, Error> {
        let package = wide(package);
        // Kept alive until AcquireCredentialsHandleW returns: the identity
        // points into them.
        let (d, u, p) = identity.map_or(("", "", ""), |id| match id.username.split_once('\\') {
            Some((d, u)) => (d, u, id.password),
            None => ("", id.username, id.password),
        });
        let mut user: Vec<u16> = u.encode_utf16().collect();
        let mut domain: Vec<u16> = d.encode_utf16().collect();
        let mut password: Vec<u16> = p.encode_utf16().collect();
        let auth = identity.map(|_| SEC_WINNT_AUTH_IDENTITY_W {
            User: user.as_mut_ptr(),
            UserLength: u32::try_from(user.len()).unwrap_or(0),
            Domain: if domain.is_empty() {
                ptr::null_mut()
            } else {
                domain.as_mut_ptr()
            },
            DomainLength: u32::try_from(domain.len()).unwrap_or(0),
            Password: password.as_mut_ptr(),
            PasswordLength: u32::try_from(password.len()).unwrap_or(0),
            Flags: SEC_WINNT_AUTH_IDENTITY_UNICODE,
        });
        let mut credentials = SecHandle::default();
        let mut expiry = 0i64;
        // SAFETY: `package` is NUL-terminated; `auth`, when set, points at
        // UTF-16 buffers that outlive the call; the handle and expiry are
        // valid places to write.
        let code = unsafe {
            AcquireCredentialsHandleW(
                ptr::null(),
                package.as_ptr(),
                SECPKG_CRED_OUTBOUND,
                ptr::null(),
                auth.as_ref()
                    .map_or(ptr::null(), |a| ptr::from_ref(a).cast()),
                None,
                ptr::null(),
                &raw mut credentials,
                &raw mut expiry,
            )
        };
        password.fill(0);
        check("AcquireCredentialsHandleW", code)?;
        Ok(Self {
            credentials,
            handle: None,
            target: wide(&format!("HTTP/{proxy_host}")),
        })
    }

    /// The next token to send, given the proxy's last one (none at first).
    pub fn step(&mut self, input: Option<&[u8]>) -> Result<Vec<u8>, Error> {
        let mut input_buffer = SecBuffer {
            cbBuffer: input.map_or(0, |i| u32::try_from(i.len()).unwrap_or(u32::MAX)),
            BufferType: SECBUFFER_TOKEN,
            pvBuffer: input.map_or(ptr::null_mut(), |i| i.as_ptr().cast_mut().cast()),
        };
        let input_desc = SecBufferDesc {
            ulVersion: SECBUFFER_VERSION,
            cBuffers: 1,
            pBuffers: &raw mut input_buffer,
        };
        let mut output_buffer = SecBuffer {
            cbBuffer: 0,
            BufferType: SECBUFFER_TOKEN,
            pvBuffer: ptr::null_mut(),
        };
        let mut output_desc = SecBufferDesc {
            ulVersion: SECBUFFER_VERSION,
            cBuffers: 1,
            pBuffers: &raw mut output_buffer,
        };
        let mut new_context = self.handle.unwrap_or_default();
        let mut attributes = 0u32;
        let mut expiry = 0i64;
        let current = self.handle.as_ref().map_or(ptr::null(), ptr::from_ref);
        // SAFETY: the credentials handle is live; `current` is null on the
        // first call and our live context after; the target is
        // NUL-terminated; the input buffer points at `input`, which
        // outlives the call; SSPI allocates the output buffer
        // (ISC_REQ_ALLOCATE_MEMORY), freed below.
        let code = unsafe {
            InitializeSecurityContextW(
                &raw const self.credentials,
                current,
                self.target.as_ptr(),
                ISC_REQ_ALLOCATE_MEMORY | ISC_REQ_CONNECTION | ISC_REQ_MUTUAL_AUTH,
                0,
                SECURITY_NATIVE_DREP,
                if input.is_some() {
                    &raw const input_desc
                } else {
                    ptr::null()
                },
                0,
                &raw mut new_context,
                &raw mut output_desc,
                &raw mut attributes,
                &raw mut expiry,
            )
        };
        // Copy and free the output first, whatever happened.
        let token = if output_buffer.pvBuffer.is_null() {
            Vec::new()
        } else {
            let len = usize::try_from(output_buffer.cbBuffer).unwrap_or(0);
            // SAFETY: SSPI wrote `cbBuffer` bytes at `pvBuffer`.
            let bytes =
                unsafe { std::slice::from_raw_parts(output_buffer.pvBuffer.cast::<u8>(), len) }
                    .to_vec();
            // SAFETY: SSPI allocated it (ISC_REQ_ALLOCATE_MEMORY); freed
            // once, here, after the copy.
            let _ = unsafe { FreeContextBuffer(output_buffer.pvBuffer) };
            bytes
        };
        let code = check("InitializeSecurityContextW", code)?;
        self.handle = Some(new_context);
        // Only packages like Digest ask for CompleteAuthToken; Negotiate,
        // Kerberos and NTLM clients don't.
        if code != SEC_E_OK && code != SEC_I_CONTINUE_NEEDED {
            return Err(Error {
                doing: "InitializeSecurityContextW (needs CompleteAuthToken)",
                code,
            });
        }
        Ok(token)
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        if let Some(context) = self.handle.take() {
            // SAFETY: our live context, deleted once.
            let _ = unsafe { DeleteSecurityContext(&raw const context) };
        }
        // SAFETY: our live credentials handle, freed once.
        let _ = unsafe { FreeCredentialsHandle(&raw const self.credentials) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first leg needs no server: NTLM's is its NEGOTIATE message, and
    /// Negotiate's wraps one (or a Kerberos ticket request) in SPNEGO.
    #[test]
    fn the_first_tokens_come_without_a_server() {
        let mut ntlm = Context::new("NTLM", "proxy.example.com", None).unwrap();
        let token = ntlm.step(None).unwrap();
        assert!(token.starts_with(b"NTLMSSP\0"), "{token:?}");
        let mut negotiate = Context::new("Negotiate", "proxy.example.com", None).unwrap();
        assert_ne!(negotiate.step(None).unwrap(), Vec::<u8>::new());
        // With an account of its own.
        let id = Identity {
            username: r"EXAMPLE\huxley-agent",
            password: "not a real password",
        };
        let mut explicit = Context::new("NTLM", "proxy.example.com", Some(&id)).unwrap();
        assert!(explicit.step(None).unwrap().starts_with(b"NTLMSSP\0"));
        assert!(!format!("{id:?}").contains("not a real"));
        assert!(Context::new("NoSuchPackage", "proxy", None).is_err());
    }
}
