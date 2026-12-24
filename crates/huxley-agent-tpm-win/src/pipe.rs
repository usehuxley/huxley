//! Who owns the kernel object behind a handle (sc-300): for the agent's
//! named pipes, the account that created the pipe. A client reads it from
//! its own end of the pipe (the handle has `READ_CONTROL`), so this works
//! for an unprivileged process looking at a SYSTEM one, where opening the
//! server's process or token would be refused. The security descriptor
//! `GetSecurityInfo` allocates is freed with `LocalFree`, and so is the SID
//! string.
#![allow(unsafe_code)]

use std::os::windows::io::{AsRawHandle as _, BorrowedHandle};
use std::ptr;

use windows_sys::Win32::Foundation::{ERROR_SUCCESS, GetLastError, LocalFree};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, GetSecurityInfo, SE_FILE_OBJECT,
};
use windows_sys::Win32::Security::{OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID};
use windows_sys::core::PWSTR;

use crate::Error;

fn win32(doing: &'static str, code: u32) -> Error {
    Error {
        doing,
        code: i32::from_ne_bytes(code.to_ne_bytes()),
    }
}

/// Frees a `LocalAlloc`ed block on drop.
struct Local(*mut core::ffi::c_void);

impl Drop for Local {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the block came from GetSecurityInfo or
            // ConvertSidToStringSidW, which allocate with LocalAlloc, and is
            // freed once, here.
            let _ = unsafe { LocalFree(self.0) };
        }
    }
}

/// The owner of the object behind `handle`, as a SID string
/// (`S-1-5-18` for SYSTEM, `S-1-5-32-544` for the Administrators group).
pub fn owner_sid(handle: BorrowedHandle<'_>) -> Result<String, Error> {
    let mut owner: PSID = ptr::null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
    // SAFETY: `handle` is open for the borrow's lifetime; the out pointers
    // are valid locals, and the parts not asked for are null, as allowed.
    let code = unsafe {
        GetSecurityInfo(
            handle.as_raw_handle(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &raw mut owner,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            &raw mut descriptor,
        )
    };
    let _descriptor = Local(descriptor);
    if code != ERROR_SUCCESS {
        return Err(win32("GetSecurityInfo", code));
    }
    if owner.is_null() {
        return Err(win32("GetSecurityInfo (no owner)", 0));
    }
    let mut text: PWSTR = ptr::null_mut();
    // SAFETY: `owner` points into `descriptor`, alive until the end of this
    // function; `text` is a valid out pointer.
    let ok = unsafe { ConvertSidToStringSidW(owner, &raw mut text) };
    if ok == 0 {
        // SAFETY: no arguments; reads the calling thread's last error.
        let code = unsafe { GetLastError() };
        return Err(win32("ConvertSidToStringSidW", code));
    }
    let _text = Local(text.cast());
    let mut len = 0usize;
    loop {
        // SAFETY: the string is NUL-terminated and we stop at the NUL, so
        // `text + len` stays within it.
        let at = unsafe { text.add(len) };
        // SAFETY: `at` points at an initialised u16 of that string.
        if unsafe { at.read() } == 0 {
            break;
        }
        len += 1;
    }
    // SAFETY: `text` points at `len` initialised u16s (counted above),
    // freed only when `_text` drops, after the copy.
    let units = unsafe { std::slice::from_raw_parts(text, len) };
    Ok(String::from_utf16_lossy(units))
}
