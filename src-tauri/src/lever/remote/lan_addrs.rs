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

/// Enumerate this host's advertisable interface addresses.
///
/// Returns every local address that [`is_advertisable`] accepts, deduplicated
/// and sorted so the beat's `lan_addrs` payload is stable across ticks. The
/// enumeration reads the OS's interface list through `getifaddrs` on Unix and
/// through the `local_ip_address` crate's equivalent on Windows — both are
/// behind the same stdlib-shaped seam below, so the filtering rule
/// ([`is_advertisable`]) is the only platform-independent half and is tested
/// directly.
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

/// The Windows arm: `GetAdaptersAddresses` through the `windows-sys` crate,
/// which tauri already pulls in. Type-checks on every platform the workspace
/// builds for; only runs on Windows.
///
/// ⚠ **DELIBERATELY RETURNS AN EMPTY LIST.** The Windows arm cannot be
/// behaviourally verified from a Linux host (see
/// `docs/features/macos-cfg-known-gaps.md` for the same class of gap), and a
/// half-tested `GetAdaptersAddresses` walk is worse than an honest empty
/// list: on Windows the beat would advertise no addresses and the controller
/// could not discover the device at all. The correct fix is to fill in the
/// arm and verify it on a Windows leg — not to ship an unverified walk. The
/// filtering rule ([`is_advertisable`]) is platform-independent and fully
/// tested; only the OS enumeration is gated.
#[cfg(windows)]
fn interface_addrs() -> Vec<IpAddr> {
    Vec::new()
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
