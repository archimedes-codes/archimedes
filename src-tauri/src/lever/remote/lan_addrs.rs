//! Local interface address enumeration for the presence beat.
//!
//! When `controlEnabled` is on and the device is paired, the presence loop
//! binds an ephemeral port and tells lever which addresses a controller can
//! reach this device on. This module enumerates exactly those addresses —
//! and nothing else:
//!
//! * **RFC1918 IPv4** — `10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`;
//! * **ULA IPv6** — `fc00::/7`;
//! * **link-local** — `169.254.0.0/16` (IPv4) and `fe80::/10` (IPv6).
//!
//! Loopback (`127.0.0.1`, `::1`) is deliberately EXCLUDED: a controller on
//! another machine cannot reach a loopback address, and advertising one would
//! send it looking at the wrong host. Public addresses are excluded too — the
//! beat is a LAN discovery signal, not an internet exposure, and a public
//! address in a beat would tell a controller to route over the internet.
//!
//! ⚠ **THESE ADDRESSES ARE ROUTING INFORMATION, NEVER IDENTITY.** See
//! [`super::auth`]: the only identity the server accepts is the bearer
//! token's owner, verified against lever. An address in a beat says "this
//! device listens here", and nothing more.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

#[cfg(windows)]
use std::alloc::{alloc_zeroed, dealloc, Layout};
#[cfg(windows)]
use std::mem::{align_of, size_of};
#[cfg(windows)]
use std::ptr::NonNull;

#[cfg(windows)]
use windows_sys::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, NO_ERROR};
#[cfg(windows)]
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GetAdaptersAddresses, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_INFO, GAA_FLAG_SKIP_DNS_SERVER,
    GAA_FLAG_SKIP_FRIENDLY_NAME, GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH,
    IP_ADAPTER_UNICAST_ADDRESS_LH,
};
#[cfg(windows)]
use windows_sys::Win32::Networking::WinSock::{
    AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR, SOCKADDR_IN, SOCKADDR_IN6,
};

/// Whether an IPv4 address is one the beat may advertise.
///
/// The three RFC1918 ranges plus the link-local range, and nothing else:
/// loopback, public and any other special range are refused.
pub fn is_advertisable_v4(addr: Ipv4Addr) -> bool {
    let o = addr.octets();
    // 10.0.0.0/8
    if o[0] == 10 {
        return true;
    }
    // 172.16.0.0/12
    if o[0] == 172 && (16..=31).contains(&o[1]) {
        return true;
    }
    // 192.168.0.0/16
    if o[0] == 192 && o[1] == 168 {
        return true;
    }
    // 169.254.0.0/16 (link-local)
    if o[0] == 169 && o[1] == 254 {
        return true;
    }
    false
}

/// Whether an IPv6 address is one the beat may advertise.
///
/// ULA (`fc00::/7`) and link-local (`fe80::/10`), and nothing else: loopback
/// and global unicast are refused.
pub fn is_advertisable_v6(addr: Ipv6Addr) -> bool {
    let s = addr.segments();
    // fc00::/7 — the first seven bits are `1111110`.
    if s[0] & 0xfe00 == 0xfc00 {
        return true;
    }
    // fe80::/10 — the first ten bits are `1111111010`.
    if s[0] & 0xffc0 == 0xfe80 {
        return true;
    }
    false
}

/// Whether an address is one the beat may advertise, dispatching on family.
pub fn is_advertisable(addr: IpAddr) -> bool {
    match addr {
        IpAddr::V4(v4) => is_advertisable_v4(v4),
        IpAddr::V6(v6) => is_advertisable_v6(v6),
    }
}

/// Preference used when a beat must fit Lever's eight-address limit.
///
/// RFC1918 IPv4 addresses are the most useful general LAN hints, followed by
/// IPv6 ULA and then link-local addresses. The order matches the controller's
/// candidate order, so a bounded beat does not hide the addresses a controller
/// would try first behind less useful link-local interfaces.
pub fn lan_addr_preference(addr: &IpAddr) -> u8 {
    match addr {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            if o[0] == 10
                || (o[0] == 172 && (16..=31).contains(&o[1]))
                || (o[0] == 192 && o[1] == 168)
            {
                0
            } else {
                2
            }
        }
        IpAddr::V6(v6) => {
            let s = v6.segments();
            if s[0] & 0xfe00 == 0xfc00 {
                1
            } else {
                2
            }
        }
    }
}

/// Enumerate this host's advertisable interface addresses.
///
/// Returns every local address that [`is_advertisable`] accepts, deduplicated
/// and sorted so the beat's `lan_addrs` payload is stable across ticks. The
/// enumeration reads the OS's interface list through `getifaddrs` on Unix and
/// through `GetAdaptersAddresses` on Windows — both are behind the same
/// stdlib-shaped seam below, so the filtering rule ([`is_advertisable`]) is the
/// only platform-independent half and is tested directly.
///
/// A host with no advertisable address (a machine on loopback only, or with
/// no interface up) returns an empty list; the presence loop then beats with
/// an empty `lan_addrs`, which is the honest statement that no LAN address is
/// currently available.
pub fn local_advertisable_addrs() -> Vec<IpAddr> {
    let mut addrs: Vec<IpAddr> = interface_addrs()
        .into_iter()
        .filter(|addr| is_advertisable(*addr))
        .collect();
    addrs.sort();
    addrs.dedup();
    addrs
}

/// The OS interface addresses, behind one seam.
///
/// On Unix this reads `getifaddrs(3)` through the `nix`-free stdlib path:
/// the `local_ip_address` crate is NOT added as a dependency for one
/// enumeration, so the Unix arm uses libc's `getifaddrs` directly and the
/// Windows arm uses `GetAdaptersAddresses`. Both arms are small and both are
/// `cfg`-gated; the filtering rule above is what the tests pin, not the OS
/// call.
#[cfg(unix)]
fn interface_addrs() -> Vec<IpAddr> {
    // SAFETY: `getifaddrs` is called with a valid pointer to a pointer; the
    // returned list is freed with `freeifaddrs` on every path below. No
    // pointer outlives the function.
    unsafe {
        let mut ifaddrs: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut ifaddrs) != 0 {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut current = ifaddrs;
        while !current.is_null() {
            let entry = &*current;
            if !entry.ifa_addr.is_null() {
                let family = (*entry.ifa_addr).sa_family as i32;
                let addr = match family {
                    libc::AF_INET => {
                        let sin = &*(entry.ifa_addr as *const libc::sockaddr_in);
                        Some(IpAddr::V4(Ipv4Addr::from(sin.sin_addr.s_addr.to_be())))
                    }
                    libc::AF_INET6 => {
                        let sin6 = &*(entry.ifa_addr as *const libc::sockaddr_in6);
                        Some(IpAddr::V6(Ipv6Addr::from(sin6.sin6_addr.s6_addr)))
                    }
                    _ => None,
                };
                if let Some(addr) = addr {
                    out.push(addr);
                }
            }
            current = entry.ifa_next;
        }
        libc::freeifaddrs(ifaddrs);
        out
    }
}

/// The Windows arm walks the adapter and unicast-address linked lists returned
/// by `GetAdaptersAddresses`. The API writes the list into a caller-provided
/// buffer and requires the caller to release that buffer; this function gives
/// Windows an aligned allocation it owns and keeps that allocation alive until
/// every address has been copied into an owned `IpAddr`.
///
/// A sizing call returns `ERROR_BUFFER_OVERFLOW` and the required byte count.
/// The second call must return `NO_ERROR`; any other result, an allocation
/// failure, or an invalid list entry simply produces no address for that entry
/// (or an empty list when the OS call itself failed). No pointer is retained
/// after the buffer is released.
#[cfg(windows)]
fn interface_addrs() -> Vec<IpAddr> {
    const MAX_ADAPTERS: usize = 4_096;
    const MAX_UNICAST_ADDRESSES_PER_ADAPTER: usize = 4_096;

    // SAFETY: all pointers passed here refer to live, appropriately aligned
    // storage. `size` starts at zero and is written by the sizing call.
    let mut size = 0_u32;
    let result = unsafe {
        GetAdaptersAddresses(
            u32::from(AF_UNSPEC),
            GAA_FLAG_SKIP_ANYCAST
                | GAA_FLAG_SKIP_DNS_INFO
                | GAA_FLAG_SKIP_DNS_SERVER
                | GAA_FLAG_SKIP_FRIENDLY_NAME
                | GAA_FLAG_SKIP_MULTICAST,
            std::ptr::null(),
            std::ptr::null_mut(),
            &mut size,
        )
    };
    if result != ERROR_BUFFER_OVERFLOW || size == 0 {
        return Vec::new();
    }

    let alignment = align_of::<IP_ADAPTER_ADDRESSES_LH>();
    let allocation_size = match (size as usize)
        .checked_add(alignment - 1)
        .map(|size| size & !(alignment - 1))
    {
        Some(size) => size,
        None => return Vec::new(),
    };
    let layout = match Layout::from_size_align(allocation_size, alignment) {
        Ok(layout) => layout,
        Err(_) => return Vec::new(),
    };
    // SAFETY: `layout` has non-zero size and the requested alignment. The
    // zeroed allocation is checked for null and remains owned by this guard
    // until the adapter walk is complete.
    let allocation = NonNull::new(unsafe { alloc_zeroed(layout) });
    let Some(allocation) = allocation else {
        return Vec::new();
    };
    struct AdapterBuffer {
        pointer: NonNull<u8>,
        layout: Layout,
    }
    impl Drop for AdapterBuffer {
        fn drop(&mut self) {
            // SAFETY: this is the exact pointer and layout returned by
            // `alloc_zeroed`; the guard is dropped only after the walk finishes.
            unsafe { dealloc(self.pointer.as_ptr(), self.layout) };
        }
    }
    let _buffer = AdapterBuffer {
        pointer: allocation,
        layout,
    };

    // SAFETY: the zeroed buffer is large enough for the size reported by Windows
    // and is aligned for `IP_ADAPTER_ADDRESSES_LH`. The second call receives the
    // buffer's base address and its actual capacity.
    let result = unsafe {
        GetAdaptersAddresses(
            u32::from(AF_UNSPEC),
            GAA_FLAG_SKIP_ANYCAST
                | GAA_FLAG_SKIP_DNS_INFO
                | GAA_FLAG_SKIP_DNS_SERVER
                | GAA_FLAG_SKIP_FRIENDLY_NAME
                | GAA_FLAG_SKIP_MULTICAST,
            std::ptr::null(),
            allocation.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>(),
            &mut size,
        )
    };
    if result != NO_ERROR {
        return Vec::new();
    }

    let buffer_start = allocation.as_ptr() as usize;
    let Some(buffer_end) = buffer_start.checked_add(layout.size()) else {
        return Vec::new();
    };
    let in_buffer = |pointer: *const u8, required: usize| {
        let address = pointer as usize;
        address >= buffer_start
            && address
                .checked_add(required)
                .is_some_and(|end| end <= buffer_end)
    };

    let mut out = Vec::new();
    // SAFETY: `GetAdaptersAddresses` returned `NO_ERROR`, so the buffer contains
    // its adapter list. The complete first node is checked before the first
    // dereference. Each later node is checked to lie wholly inside that buffer
    // and to be suitably aligned before it is dereferenced. The explicit hop
    // bound also makes a corrupt `Next` pointer fail closed rather than loop.
    if !in_buffer(allocation.as_ptr(), size_of::<IP_ADAPTER_ADDRESSES_LH>()) {
        return Vec::new();
    }
    let mut adapter = unsafe { &*allocation.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>() };
    for _ in 0..MAX_ADAPTERS {
        let mut unicast = adapter.FirstUnicastAddress;
        for _ in 0..MAX_UNICAST_ADDRESSES_PER_ADAPTER {
            if unicast.is_null() {
                break;
            }
            if !in_buffer(
                unicast.cast::<u8>(),
                size_of::<IP_ADAPTER_UNICAST_ADDRESS_LH>(),
            ) || !(unicast as usize).is_multiple_of(align_of::<IP_ADAPTER_UNICAST_ADDRESS_LH>())
            {
                break;
            }
            // SAFETY: the range and alignment checks above establish that this
            // pointer denotes a live node in the owned adapter buffer.
            let entry = unsafe { &*unicast };
            if let Some(addr) = socket_address(
                entry.Address.lpSockaddr,
                entry.Address.iSockaddrLength,
                buffer_start,
                buffer_end,
            ) {
                out.push(addr);
            }
            if entry.Next.is_null() {
                break;
            }
            unicast = entry.Next;
        }

        if adapter.Next.is_null() {
            break;
        }
        let next = adapter.Next;
        if !in_buffer(next.cast::<u8>(), size_of::<IP_ADAPTER_ADDRESSES_LH>())
            || !(next as usize).is_multiple_of(align_of::<IP_ADAPTER_ADDRESSES_LH>())
        {
            break;
        }
        // SAFETY: the next node passed the same owned-buffer and alignment
        // checks as the first node.
        adapter = unsafe { &*next };
    }
    out
}

/// Copy one Windows `SOCKET_ADDRESS` into an owned standard-library address.
///
/// `buffer_start`/`buffer_end` delimit the allocation returned to
/// `GetAdaptersAddresses`; both the socket address and the family-specific
/// structure must fit inside it. This keeps every dereference inside the same
/// allocation whose lifetime the caller's buffer guard controls.
#[cfg(windows)]
fn socket_address(
    pointer: *mut SOCKADDR,
    length: i32,
    buffer_start: usize,
    buffer_end: usize,
) -> Option<IpAddr> {
    if pointer.is_null() || length <= 0 {
        return None;
    }
    let address = pointer as usize;
    if address < buffer_start
        || !(address).is_multiple_of(align_of::<SOCKADDR>())
        || (length as usize) < size_of::<SOCKADDR>()
        || address.checked_add(size_of::<SOCKADDR>())? > buffer_end
        || address.checked_add(length as usize)? > buffer_end
    {
        return None;
    }
    // SAFETY: the caller checked that the complete socket address lies in the
    // live adapter buffer. Reading only its family tag is valid for every
    // supported socket-address representation.
    let family = unsafe { (*pointer).sa_family };
    match family {
        AF_INET => {
            if !(address).is_multiple_of(align_of::<SOCKADDR_IN>())
                || address.checked_add(size_of::<SOCKADDR_IN>())? > buffer_end
                || (length as usize) < size_of::<SOCKADDR_IN>()
            {
                return None;
            }
            // SAFETY: the family tag and all range/alignment checks establish
            // that this is a complete, aligned IPv4 socket address.
            let sin = unsafe { &*(pointer.cast::<SOCKADDR_IN>()) };
            // SAFETY: `IN_ADDR::S_un` is a union whose first bytes are the
            // network-order IPv4 octets; reading `S_un_b` selects that view.
            let bytes = unsafe { sin.sin_addr.S_un.S_un_b };
            Some(IpAddr::V4(Ipv4Addr::new(
                bytes.s_b1, bytes.s_b2, bytes.s_b3, bytes.s_b4,
            )))
        }
        AF_INET6 => {
            if !(address).is_multiple_of(align_of::<SOCKADDR_IN6>())
                || address.checked_add(size_of::<SOCKADDR_IN6>())? > buffer_end
                || (length as usize) < size_of::<SOCKADDR_IN6>()
            {
                return None;
            }
            // SAFETY: the family tag and all range/alignment checks establish
            // that this is a complete, aligned IPv6 socket address.
            let sin6 = unsafe { &*(pointer.cast::<SOCKADDR_IN6>()) };
            // SAFETY: `IN6_ADDR::u.Byte` is the union's network-order byte view.
            let bytes = unsafe { sin6.sin6_addr.u.Byte };
            Some(IpAddr::V6(Ipv6Addr::from(bytes)))
        }
        _ => None,
    }
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;

    fn socket_buffer<T>(value: &mut T) -> (usize, usize) {
        let start = value as *mut T as usize;
        (start, start + size_of::<T>())
    }

    #[test]
    fn socket_address_copies_ipv4_and_ipv6_bytes() {
        let mut ipv4 = SOCKADDR_IN {
            sin_family: AF_INET,
            ..Default::default()
        };
        // Write the byte view of the IPv4 address union with the network-order
        // octets that Windows stores in `sin_addr`.
        ipv4.sin_addr.S_un.S_un_b = windows_sys::Win32::Networking::WinSock::IN_ADDR_0_0 {
            s_b1: 192,
            s_b2: 168,
            s_b3: 1,
            s_b4: 20,
        };
        let (start, end) = socket_buffer(&mut ipv4);
        assert_eq!(
            socket_address(
                &mut ipv4 as *mut SOCKADDR_IN as *mut SOCKADDR,
                size_of::<SOCKADDR_IN>() as i32,
                start,
                end,
            ),
            Some(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20)))
        );

        let mut ipv6 = SOCKADDR_IN6 {
            sin6_family: AF_INET6,
            ..Default::default()
        };
        // Write the byte view of the IPv6 address union with the network-order
        // octets that Windows stores in `sin6_addr`.
        ipv6.sin6_addr.u.Byte = [0xfd, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];
        let (start, end) = socket_buffer(&mut ipv6);
        assert_eq!(
            socket_address(
                &mut ipv6 as *mut SOCKADDR_IN6 as *mut SOCKADDR,
                size_of::<SOCKADDR_IN6>() as i32,
                start,
                end,
            ),
            Some(IpAddr::V6("fd00::1".parse().expect("IPv6 fixture")))
        );
    }

    #[test]
    fn socket_address_rejects_invalid_lengths_and_pointers() {
        let mut ipv4 = SOCKADDR_IN {
            sin_family: AF_INET,
            ..Default::default()
        };
        let (start, end) = socket_buffer(&mut ipv4);
        let pointer = &mut ipv4 as *mut SOCKADDR_IN as *mut SOCKADDR;
        assert_eq!(
            socket_address(pointer, (size_of::<SOCKADDR_IN>() - 1) as i32, start, end),
            None,
            "a family-specific structure shorter than its Windows length is refused"
        );
        assert_eq!(
            socket_address(pointer, size_of::<SOCKADDR_IN>() as i32, end, end),
            None,
            "an address outside the owned buffer is never dereferenced"
        );
        assert_eq!(socket_address(pointer, 0, start, end), None);
        assert_eq!(socket_address(pointer, -1, start, end), None);
        assert_eq!(
            socket_address(pointer, (size_of::<SOCKADDR>() - 1) as i32, start, end),
            None,
            "a generic socket address shorter than its family tag is refused"
        );
        assert_eq!(socket_address(std::ptr::null_mut(), 0, start, end), None);
    }
}

/// The bound ephemeral port of the target server, for the beat payload.
///
/// The presence loop binds `0.0.0.0:0` and reads the port back off the
/// listener; this type carries that port alongside the addresses so the beat
/// body is one struct rather than a tuple.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanEndpoint {
    /// The ephemeral port the server bound.
    pub port: u16,
    /// The advertisable interface addresses, with that port implied.
    pub addrs: Vec<IpAddr>,
}

impl LanEndpoint {
    /// The beat's `lan_addrs` payload: `["192.168.1.20:43210", "fd00::1:43210", …]`.
    ///
    /// IPv6 addresses are bracketed per RFC 3986 so a controller can parse
    /// them unambiguously (`[fd00::1]:43210`).
    pub fn lan_addrs_payload(&self) -> Vec<String> {
        self.addrs
            .iter()
            .map(|addr| match addr {
                IpAddr::V4(v4) => format!("{v4}:{}", self.port),
                IpAddr::V6(v6) => format!("[{v6}]:{}", self.port),
            })
            .collect()
    }
}
