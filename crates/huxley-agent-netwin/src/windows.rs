//! The IP Helper and Winsock calls. Every handle and table is owned by a
//! guard that frees it on drop; every buffer is a live Rust allocation
//! whose length is passed with it. Table rows are read as bytes and parsed
//! in safe code where they hold unions.
#![allow(unsafe_code)]

use std::net::IpAddr;
use std::os::windows::io::{AsRawSocket as _, BorrowedSocket};
use std::ptr;
use std::time::Duration;

use windows_sys::Win32::Foundation::{
    ERROR_SUCCESS, GetLastError, HANDLE, INVALID_HANDLE_VALUE, WIN32_ERROR,
};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GetIpNetTable2, GetUnicastIpAddressTable, ICMP_ECHO_REPLY, ICMPV6_ECHO_REPLY_LH,
    IP_SUCCESS, Icmp6CreateFile, Icmp6SendEcho2, IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho2,
    MIB_IPNET_ROW2, MIB_IPNET_TABLE2, MIB_UNICASTIPADDRESS_ROW, MIB_UNICASTIPADDRESS_TABLE,
};
use windows_sys::Win32::Networking::WinSock::{
    AF_INET6, AF_UNSPEC, IN6_ADDR, IN6_ADDR_0, SIO_TCP_INITIAL_RTO, SOCKADDR_IN6, SOCKADDR_INET,
    SOCKET_ERROR, TCP_INITIAL_RTO_PARAMETERS, WSAGetLastError, WSAIoctl,
};

use crate::{Address, Error, Neighbour, TAG, sockaddr_inet};

fn failed(doing: &'static str, code: WIN32_ERROR) -> Error {
    Error { doing, code }
}

fn last_error(doing: &'static str) -> Error {
    // SAFETY: no arguments; reads the calling thread's last error.
    let code = unsafe { GetLastError() };
    failed(doing, code)
}

/// A table `GetIpNetTable2` or `GetUnicastIpAddressTable` allocated,
/// freed on drop.
struct MibTable(*mut core::ffi::c_void);

impl Drop for MibTable {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the table came from an IP Helper `Get*Table2` call,
            // which allocates it for FreeMibTable, and is freed once, here.
            unsafe { FreeMibTable(self.0) };
        }
    }
}

/// The rows of a table laid out as `{ NumEntries: u32, Table: [Row; n] }`
/// (`Table` at `offset`), borrowed from the guard that owns it.
fn rows<Row>(table: &MibTable, count: u32, offset: usize) -> &[Row] {
    let n = usize::try_from(count).unwrap_or(0);
    if n == 0 || table.0.is_null() {
        return &[];
    }
    let first = table.0.cast::<u8>().wrapping_add(offset).cast::<Row>();
    // SAFETY: IP Helper laid out `n` rows from `offset`, properly aligned
    // (the struct's own layout), alive until `table` drops, which outlives
    // the returned borrow.
    unsafe { std::slice::from_raw_parts(first, n) }
}

/// A `SOCKADDR_INET`'s bytes, for [`sockaddr_inet`].
fn address_bytes(address: &SOCKADDR_INET) -> &[u8] {
    let at = ptr::from_ref(address).cast::<u8>();
    // SAFETY: `address` is a live, initialised value of this size, and any
    // byte pattern is a valid `u8`.
    unsafe { std::slice::from_raw_parts(at, size_of::<SOCKADDR_INET>()) }
}

/// The table's entry count, its first field.
fn count(table: &MibTable) -> u32 {
    if table.0.is_null() {
        return 0;
    }
    // SAFETY: a non-null table from IP Helper starts with its u32
    // `NumEntries`, aligned for it.
    unsafe { table.0.cast::<u32>().read() }
}

/// The ARP and NDP neighbour tables, every interface.
pub fn neighbours() -> Result<Vec<Neighbour>, Error> {
    let mut table: *mut MIB_IPNET_TABLE2 = ptr::null_mut();
    // SAFETY: `table` is a valid out pointer; the table it gets is freed by
    // the guard below.
    let code = unsafe { GetIpNetTable2(AF_UNSPEC, &raw mut table) };
    let table = MibTable(table.cast());
    if code != ERROR_SUCCESS {
        return Err(failed("GetIpNetTable2", code));
    }
    let n = count(&table);
    let rows: &[MIB_IPNET_ROW2] = rows(&table, n, std::mem::offset_of!(MIB_IPNET_TABLE2, Table));
    Ok(rows
        .iter()
        .filter_map(|row| {
            let ip = sockaddr_inet(address_bytes(&row.Address))?;
            let len = usize::try_from(row.PhysicalAddressLength)
                .unwrap_or(0)
                .min(row.PhysicalAddress.len());
            Some(Neighbour {
                ip,
                mac: row.PhysicalAddress[..len].to_vec(),
                state: row.State,
            })
        })
        .collect())
}

/// The device's own unicast addresses, every interface.
pub fn addresses() -> Result<Vec<Address>, Error> {
    let mut table: *mut MIB_UNICASTIPADDRESS_TABLE = ptr::null_mut();
    // SAFETY: `table` is a valid out pointer; the table it gets is freed by
    // the guard below.
    let code = unsafe { GetUnicastIpAddressTable(AF_UNSPEC, &raw mut table) };
    let table = MibTable(table.cast());
    if code != ERROR_SUCCESS {
        return Err(failed("GetUnicastIpAddressTable", code));
    }
    let n = count(&table);
    let rows: &[MIB_UNICASTIPADDRESS_ROW] = rows(
        &table,
        n,
        std::mem::offset_of!(MIB_UNICASTIPADDRESS_TABLE, Table),
    );
    Ok(rows
        .iter()
        .filter_map(|row| {
            Some(Address {
                ip: sockaddr_inet(address_bytes(&row.Address))?,
                prefix: row.OnLinkPrefixLength,
            })
        })
        .collect())
}

/// An ICMP handle, closed on drop.
struct Icmp(HANDLE);

impl Icmp {
    fn open(v6: bool) -> Result<Self, Error> {
        let handle = if v6 {
            // SAFETY: no arguments; the handle is closed by the guard.
            unsafe { Icmp6CreateFile() }
        } else {
            // SAFETY: no arguments; the handle is closed by the guard.
            unsafe { IcmpCreateFile() }
        };
        if handle == INVALID_HANDLE_VALUE || handle.is_null() {
            return Err(last_error(if v6 {
                "Icmp6CreateFile"
            } else {
                "IcmpCreateFile"
            }));
        }
        Ok(Self(handle))
    }
}

impl Drop for Icmp {
    fn drop(&mut self) {
        // SAFETY: the handle came from Icmp(6)CreateFile and is closed
        // once, here.
        let _ = unsafe { IcmpCloseHandle(self.0) };
    }
}

/// Whether this process may send ICMP echoes (IPv6 or IPv4).
pub fn icmp_available(v6: bool) -> Result<(), Error> {
    Icmp::open(v6).map(drop)
}

/// The reply buffer: room for a reply, our payload, an ICMP error's 8
/// bytes and an `IO_STATUS_BLOCK`, with plenty to spare; `u64`s, so a reply
/// read from its start is aligned.
const REPLY_WORDS: usize = 64;

/// Sends one echo to `ip` and waits up to `timeout` for the reply: the
/// round trip in milliseconds (at least 1), or `None` when nothing (or an
/// error, such as unreachable) came back. Blocks the calling thread.
pub fn ping(ip: IpAddr, timeout: Duration) -> Result<Option<u32>, Error> {
    let timeout = u32::try_from(timeout.as_millis())
        .unwrap_or(u32::MAX)
        .max(1);
    let mut reply = [0u64; REPLY_WORDS];
    let reply_size = u32::try_from(size_of_val(&reply)).unwrap_or(0);
    let payload = TAG;
    let payload_size = u16::try_from(payload.len()).unwrap_or(0);
    match ip {
        IpAddr::V4(v4) => {
            let icmp = Icmp::open(false)?;
            // IPAddr: the address in network byte order, as it sits in
            // memory.
            let destination = u32::from_ne_bytes(v4.octets());
            // SAFETY: a live ICMP handle; no event or APC, so the call is
            // synchronous; the payload and reply buffers are live locals
            // of the sizes passed; no IP options.
            let n = unsafe {
                IcmpSendEcho2(
                    icmp.0,
                    ptr::null_mut(),
                    None,
                    ptr::null(),
                    destination,
                    payload.as_ptr().cast(),
                    payload_size,
                    ptr::null(),
                    reply.as_mut_ptr().cast(),
                    reply_size,
                    timeout,
                )
            };
            if n == 0 {
                return Ok(None);
            }
            // SAFETY: with at least one reply, the buffer starts with an
            // ICMP_ECHO_REPLY, which the u64 buffer aligns; the struct is
            // plain data.
            let echo = unsafe { reply.as_ptr().cast::<ICMP_ECHO_REPLY>().read() };
            Ok((echo.Status == IP_SUCCESS && echo.Address == destination)
                .then_some(echo.RoundTripTime.max(1)))
        }
        IpAddr::V6(v6) => {
            let icmp = Icmp::open(true)?;
            let source = SOCKADDR_IN6 {
                sin6_family: AF_INET6,
                ..SOCKADDR_IN6::default()
            };
            let destination = SOCKADDR_IN6 {
                sin6_family: AF_INET6,
                sin6_addr: IN6_ADDR {
                    u: IN6_ADDR_0 { Byte: v6.octets() },
                },
                ..SOCKADDR_IN6::default()
            };
            // SAFETY: a live ICMP handle; no event or APC, so the call is
            // synchronous; the addresses, payload and reply buffer are live
            // locals of the sizes passed; no IP options.
            let n = unsafe {
                Icmp6SendEcho2(
                    icmp.0,
                    ptr::null_mut(),
                    None,
                    ptr::null(),
                    &raw const source,
                    &raw const destination,
                    payload.as_ptr().cast(),
                    payload_size,
                    ptr::null(),
                    reply.as_mut_ptr().cast(),
                    reply_size,
                    timeout,
                )
            };
            if n == 0 {
                return Ok(None);
            }
            // SAFETY: with at least one reply, the buffer starts with an
            // ICMPV6_ECHO_REPLY, which the u64 buffer aligns; the struct is
            // plain data.
            let echo = unsafe { reply.as_ptr().cast::<ICMPV6_ECHO_REPLY_LH>().read() };
            Ok((echo.Status == IP_SUCCESS).then_some(echo.RoundTripTime.max(1)))
        }
    }
}

/// `TCP_INITIAL_RTO_NO_SYN_RETRANSMISSIONS`, as the C header has it
/// (`(UCHAR)-2`; the bindings spell it as a `u16`).
const NO_SYN_RETRANSMISSIONS: u8 = 0xfe;
/// `TCP_INITIAL_RTO_UNSPECIFIED_RTT` (`(USHORT)-1`): the system's own.
const UNSPECIFIED_RTT: u16 = 0xffff;

/// Makes a connect on `socket` (a TCP socket, not yet connected) fail as
/// soon as the peer refuses it. Windows otherwise answers a refusal by
/// retrying the SYN for about two seconds; with no SYN retransmissions, a
/// reset ends the connect at once (`WSAECONNREFUSED`). A silent peer still
/// times out.
pub fn fail_fast_on_refusal(socket: BorrowedSocket<'_>) -> Result<(), Error> {
    let params = TCP_INITIAL_RTO_PARAMETERS {
        Rtt: UNSPECIFIED_RTT,
        MaxSynRetransmissions: NO_SYN_RETRANSMISSIONS,
    };
    let mut returned = 0u32;
    let raw = usize::try_from(socket.as_raw_socket()).unwrap_or(usize::MAX);
    // SAFETY: `socket` is open for the borrow's lifetime; the input is a
    // live local of the size passed; no output buffer, overlapped I/O or
    // completion routine; `returned` is a valid out pointer.
    let code = unsafe {
        WSAIoctl(
            raw,
            SIO_TCP_INITIAL_RTO,
            (&raw const params).cast(),
            u32::try_from(size_of::<TCP_INITIAL_RTO_PARAMETERS>()).unwrap_or(0),
            ptr::null_mut(),
            0,
            &raw mut returned,
            ptr::null_mut(),
            None,
        )
    };
    if code == SOCKET_ERROR {
        // SAFETY: no arguments; reads the calling thread's last socket
        // error.
        let code = unsafe { WSAGetLastError() };
        return Err(failed(
            "WSAIoctl(SIO_TCP_INITIAL_RTO)",
            u32::try_from(code).unwrap_or(0),
        ));
    }
    Ok(())
}
