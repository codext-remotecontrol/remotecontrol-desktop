//! Hardware (MAC) addresses of this computer's wired and wireless network adapters, for wake-on-LAN.
//!
//! | | where from | what counts as physical |
//! |---|---|---|
//! | macOS | `getifaddrs` (`AF_LINK`) | Ethernet-type links named `en*` (no `bridge`, `utun`, `awdl`, `llw`, `anpi`, `ap`) |
//! | Windows | `GetIfTable2` | Ethernet and Wi-Fi with a connector, no filter, Bluetooth or virtual adapters |
//! | Linux | `/sys/class/net` | Ethernet-type links backed by a device (no bridges, veth, tun, Docker, VPNs) |

/// At most this many addresses are reported.
pub const MAX_MACS: usize = 8;

/// One network adapter as the OS lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Adapter {
    pub name: String,
    pub mac: [u8; 6],
    /// Connected now (link up, on macOS also with an IPv4 address).
    pub active: bool,
}

/// MAC addresses of the physical Ethernet and Wi-Fi adapters, connected ones first (see [`select`]).
pub fn wake_macs() -> Vec<[u8; 6]> {
    select(physical_adapters())
}

/// A usable unicast address: not all zero, not multicast or broadcast.
pub fn is_unicast(mac: [u8; 6]) -> bool {
    mac != [0; 6] && mac[0] & 1 == 0
}

/// Set for addresses not burned into the hardware (random Wi-Fi addresses, virtual adapters, Thunderbolt ports).
fn locally_administered(mac: [u8; 6]) -> bool {
    mac[0] & 2 != 0
}

/// "aa:bb:cc:dd:ee:ff"
pub fn format_mac(mac: [u8; 6]) -> String {
    mac.iter()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(":")
}

/// Parses "aa:bb:cc:dd:ee:ff" or "AA-BB-CC-DD-EE-FF".
pub fn parse_mac(s: &str) -> Option<[u8; 6]> {
    let mut mac = [0u8; 6];
    let mut parts = s.trim().split([':', '-']);
    for b in &mut mac {
        let p = parts.next()?;
        if p.len() != 2 {
            return None;
        }
        *b = u8::from_str_radix(p, 16).ok()?;
    }
    parts.next().is_none().then_some(mac)
}

/// Keeps unicast addresses, drops idle adapters with a locally administered address (likely random or virtual),
/// puts connected adapters first, removes duplicates and keeps at most [`MAX_MACS`].
pub fn select(mut adapters: Vec<Adapter>) -> Vec<[u8; 6]> {
    adapters.retain(|a| is_unicast(a.mac) && (a.active || !locally_administered(a.mac)));
    adapters.sort_by_key(|a| !a.active);
    let mut out: Vec<[u8; 6]> = Vec::new();
    for a in adapters {
        if !out.contains(&a.mac) {
            out.push(a.mac);
        }
    }
    out.truncate(MAX_MACS);
    out
}

/// Linux interface names of virtual links, as a second check next to the missing backing device.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn virtual_link_name(name: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "lo",
        "docker",
        "br-",
        "veth",
        "virbr",
        "vnet",
        "vmnet",
        "vboxnet",
        "tun",
        "tap",
        "wg",
        "tailscale",
        "zt",
    ];
    PREFIXES.iter().any(|p| name.starts_with(p))
}

/// Windows adapter descriptions of virtual adapters (Hyper-V, VMs, VPNs, Wi-Fi Direct, Bluetooth).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn virtual_adapter_description(description: &str) -> bool {
    const WORDS: &[&str] = &[
        "virtual",
        "hyper-v",
        "vmware",
        "virtualbox",
        "tap-windows",
        "tailscale",
        "wireguard",
        "wintun",
        "vpn",
        "bluetooth",
        "loopback",
        "npcap",
        "zerotier",
    ];
    let d = description.to_lowercase();
    WORDS.iter().any(|w| d.contains(w))
}

#[cfg(target_os = "macos")]
fn physical_adapters() -> Vec<Adapter> {
    use std::collections::HashSet;
    use std::ffi::CStr;

    const IFT_ETHER: u8 = 0x06;
    const SDL_DATA_OFFSET: usize = 8;
    let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: on success `list` is a linked list owned by us until freeifaddrs.
    if unsafe { libc::getifaddrs(&mut list) } != 0 {
        tracing::warn!(
            "listing network interfaces failed: {}",
            std::io::Error::last_os_error()
        );
        return Vec::new();
    }
    let mut links = Vec::new();
    let mut with_ipv4 = HashSet::new();
    let mut cur = list;
    while !cur.is_null() {
        // SAFETY: every node and the addresses it points to stay valid until freeifaddrs.
        let ifa = unsafe { &*cur };
        cur = ifa.ifa_next;
        if ifa.ifa_addr.is_null() || ifa.ifa_name.is_null() {
            continue;
        }
        let name = unsafe { CStr::from_ptr(ifa.ifa_name) }
            .to_string_lossy()
            .into_owned();
        let family = i32::from(unsafe { (*ifa.ifa_addr).sa_family });
        if family == libc::AF_INET {
            with_ipv4.insert(name);
            continue;
        }
        if family != libc::AF_LINK
            || ifa.ifa_flags & libc::IFF_LOOPBACK as u32 != 0
            || !name.starts_with("en")
        {
            continue;
        }
        let dl = ifa.ifa_addr as *const libc::sockaddr_dl;
        let (len, kind, nlen, alen) = unsafe {
            (
                (*dl).sdl_len as usize,
                (*dl).sdl_type,
                (*dl).sdl_nlen as usize,
                (*dl).sdl_alen as usize,
            )
        };
        if kind != IFT_ETHER || alen != 6 || SDL_DATA_OFFSET + nlen + alen > len {
            continue;
        }
        let mut mac = [0u8; 6];
        // SAFETY: the address follows the name in sdl_data, within sdl_len (checked above); sdl_data may be longer
        // than its declared 12 bytes, so it is read through a pointer.
        unsafe {
            let data = std::ptr::addr_of!((*dl).sdl_data) as *const u8;
            std::ptr::copy_nonoverlapping(data.add(nlen), mac.as_mut_ptr(), 6);
        }
        let up = (libc::IFF_UP | libc::IFF_RUNNING) as u32;
        links.push((name, mac, ifa.ifa_flags & up == up));
    }
    // SAFETY: `list` came from getifaddrs and is not used afterwards.
    unsafe { libc::freeifaddrs(list) };
    links
        .into_iter()
        .map(|(name, mac, running)| Adapter {
            active: running && with_ipv4.contains(&name),
            name,
            mac,
        })
        .collect()
}

#[cfg(target_os = "linux")]
fn physical_adapters() -> Vec<Adapter> {
    const ARPHRD_ETHER: &str = "1";
    let dir = match std::fs::read_dir("/sys/class/net") {
        Ok(d) => d,
        Err(e) => {
            tracing::warn!("listing network interfaces failed: {e}");
            return Vec::new();
        }
    };
    dir.flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = entry.path();
            if virtual_link_name(&name) || !path.join("device").exists() {
                return None;
            }
            let read = |file: &str| {
                std::fs::read_to_string(path.join(file))
                    .ok()
                    .map(|s| s.trim().to_string())
            };
            if read("type")? != ARPHRD_ETHER {
                return None;
            }
            let mac = parse_mac(&read("address")?)?;
            let active = read("operstate").as_deref() == Some("up");
            Some(Adapter { name, mac, active })
        })
        .collect()
}

#[cfg(target_os = "windows")]
fn physical_adapters() -> Vec<Adapter> {
    use windows::Win32::NetworkManagement::IpHelper::{
        FreeMibTable, GetIfTable2, IF_TYPE_ETHERNET_CSMACD, IF_TYPE_IEEE80211, MIB_IF_TABLE2,
    };
    use windows::Win32::NetworkManagement::Ndis::{
        MediaConnectStateConnected, NdisPhysicalMediumBluetooth,
    };

    // Bits of MIB_IF_ROW2.InterfaceAndOperStatusFlags.
    const FILTER_INTERFACE: u8 = 1 << 1;
    const CONNECTOR_PRESENT: u8 = 1 << 2;
    fn text(chars: &[u16]) -> String {
        let end = chars.iter().position(|&c| c == 0).unwrap_or(chars.len());
        String::from_utf16_lossy(&chars[..end])
    }

    let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
    // SAFETY: on success GetIfTable2 allocates the table; it is freed with FreeMibTable below.
    let status = unsafe { GetIfTable2(&mut table) };
    if status.0 != 0 || table.is_null() {
        tracing::warn!("listing network interfaces failed: error {}", status.0);
        return Vec::new();
    }
    // SAFETY: the table holds NumEntries rows.
    let rows = unsafe {
        std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize)
    };
    let adapters = rows
        .iter()
        .filter(|row| {
            let flags = row.InterfaceAndOperStatusFlags._bitfield;
            matches!(row.Type, IF_TYPE_ETHERNET_CSMACD | IF_TYPE_IEEE80211)
                && row.PhysicalAddressLength == 6
                && flags & CONNECTOR_PRESENT != 0
                && flags & FILTER_INTERFACE == 0
                && row.PhysicalMediumType != NdisPhysicalMediumBluetooth
                && !virtual_adapter_description(&text(&row.Description))
        })
        .map(|row| {
            let mut mac = [0u8; 6];
            mac.copy_from_slice(&row.PhysicalAddress[..6]);
            Adapter {
                name: text(&row.Alias),
                mac,
                active: row.MediaConnectState == MediaConnectStateConnected,
            }
        })
        .collect();
    // SAFETY: `table` came from GetIfTable2 and is not used afterwards.
    unsafe { FreeMibTable(table as *const _) };
    adapters
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
fn physical_adapters() -> Vec<Adapter> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adapter(name: &str, mac: [u8; 6], active: bool) -> Adapter {
        Adapter {
            name: name.into(),
            mac,
            active,
        }
    }

    const WIRED: [u8; 6] = [0x00, 0x00, 0x5e, 0x00, 0x53, 0x01];
    const WIFI: [u8; 6] = [0x00, 0x00, 0x5e, 0x00, 0x53, 0x02];

    #[test]
    fn format_and_parse() {
        assert_eq!(format_mac(WIRED), "00:00:5e:00:53:01");
        assert_eq!(parse_mac("00:00:5e:00:53:01"), Some(WIRED));
        assert_eq!(parse_mac(" 00-00-5E-00-53-01\n"), Some(WIRED));
        for bad in [
            "",
            "00:00:5e:00:53",
            "00:00:5e:00:53:01:02",
            "0:00:5e:00:53:01",
            "zz:00:5e:00:53:01",
        ] {
            assert_eq!(parse_mac(bad), None, "{bad}");
        }
    }

    #[test]
    fn selects_physical_unicast_connected_first() {
        let random = [0x3a, 0x11, 0x22, 0x33, 0x44, 0x55];
        let picked = select(vec![
            adapter("en1", random, false),
            adapter("en0", WIFI, false),
            adapter("eth0", WIRED, true),
            adapter("zero", [0; 6], true),
            adapter("multicast", [0x01, 0x00, 0x5e, 0x00, 0x00, 0x01], true),
            adapter("broadcast", [0xff; 6], true),
            adapter("dup", WIRED, false),
        ]);
        assert_eq!(picked, vec![WIRED, WIFI]);
        // A connected adapter keeps its locally administered (private Wi-Fi) address.
        assert_eq!(select(vec![adapter("en0", random, true)]), vec![random]);
        let many = (0..20u8)
            .map(|i| adapter("en", [0, 0, 0x5e, 0, 0x53, i], true))
            .collect();
        assert_eq!(select(many).len(), MAX_MACS);
    }

    #[test]
    fn recognizes_virtual_adapters() {
        for name in [
            "lo",
            "docker0",
            "br-1a2b",
            "veth12",
            "virbr0",
            "tun0",
            "tailscale0",
            "wg0",
            "zt5u4y",
        ] {
            assert!(virtual_link_name(name), "{name}");
        }
        for name in ["eth0", "enp3s0", "wlan0", "wlp2s0", "eno1"] {
            assert!(!virtual_link_name(name), "{name}");
        }
        for d in [
            "Hyper-V Virtual Ethernet Adapter",
            "Microsoft Wi-Fi Direct Virtual Adapter #2",
            "TAP-Windows Adapter V9",
            "Tailscale Tunnel",
            "Bluetooth Device (Personal Area Network)",
            "VirtualBox Host-Only Ethernet Adapter",
        ] {
            assert!(virtual_adapter_description(d), "{d}");
        }
        for d in [
            "Intel(R) Ethernet Connection (7) I219-V",
            "Realtek PCIe GbE Family Controller",
            "Intel(R) Wi-Fi 6 AX201 160MHz",
        ] {
            assert!(!virtual_adapter_description(d), "{d}");
        }
    }

    #[test]
    fn this_computer_reports_only_valid_addresses() {
        let macs = wake_macs();
        assert!(macs.len() <= MAX_MACS);
        assert!(macs.iter().all(|m| is_unicast(*m)));
    }
}
