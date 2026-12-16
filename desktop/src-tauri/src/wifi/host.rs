//! The address of the device that runs the Wi-Fi this computer is on, from the
//! computer's own network settings. On a camera's network that is the camera:
//! it hands out the addresses there. Nothing is sent to find it.

use std::net::Ipv4Addr;

/// A camera can only be on a private network.
fn usable(ip: Ipv4Addr) -> Option<Ipv4Addr> {
    (ip.is_private() || ip.is_link_local()).then_some(ip)
}

/// Asks macOS's own tools, with fixed arguments. This is how the camera was
/// found in the first test on a real one.
#[cfg(target_os = "macos")]
pub fn current() -> Option<Ipv4Addr> {
    let ask = |tool: &str, args: &[&str]| {
        let out = std::process::Command::new(tool).args(args).output().ok()?;
        String::from_utf8(out.stdout).ok()
    };
    let ports = ask("/usr/sbin/networksetup", &["-listallhardwareports"])?;
    let port = wifi_port(&ports)?;
    ["server_identifier", "router"].iter().find_map(|option| ask("/usr/sbin/ipconfig", &["getoption", port, option])?.trim().parse().ok().and_then(usable))
}

/// The Wi-Fi device name in `networksetup -listallhardwareports`.
#[cfg(any(target_os = "macos", test))]
fn wifi_port(ports: &str) -> Option<&str> {
    let mut lines = ports.lines();
    lines.find(|l| l.trim() == "Hardware Port: Wi-Fi")?;
    let device = lines.next()?.trim().strip_prefix("Device: ")?;
    (!device.is_empty() && device.bytes().all(|b| b.is_ascii_alphanumeric())).then_some(device)
}

#[cfg(windows)]
pub fn current() -> Option<Ipv4Addr> {
    use windows::Win32::NetworkManagement::IpHelper::{GetAdaptersAddresses, GAA_FLAG_INCLUDE_GATEWAYS, IF_TYPE_IEEE80211, IP_ADAPTER_ADDRESSES_LH};
    use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN, SOCKET_ADDRESS};

    fn ipv4(a: &SOCKET_ADDRESS) -> Option<Ipv4Addr> {
        if a.lpSockaddr.is_null() || (a.iSockaddrLength as usize) < std::mem::size_of::<SOCKADDR_IN>() {
            return None;
        }
        // SAFETY: non-null and long enough for a SOCKADDR_IN, checked above; it
        // points into the buffer GetAdaptersAddresses filled, still alive here.
        let s = unsafe { a.lpSockaddr.cast::<SOCKADDR_IN>().read_unaligned() };
        if s.sin_family != AF_INET {
            return None;
        }
        // SAFETY: every bit pattern of this union is a valid u32.
        usable(Ipv4Addr::from(unsafe { s.sin_addr.S_un.S_addr }.to_ne_bytes()))
    }

    // u64 elements keep the buffer aligned for the structures in it.
    let mut buffer = vec![0u64; 32 * 1024 / 8];
    for _ in 0..3 {
        let mut size = (buffer.len() * 8) as u32;
        let first = buffer.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        // SAFETY: `first` points to `size` writable, aligned bytes.
        let code = unsafe { GetAdaptersAddresses(u32::from(AF_INET.0), GAA_FLAG_INCLUDE_GATEWAYS, None, Some(first), &mut size) };
        if code == 111 {
            buffer = vec![0u64; (size as usize).min(1 << 20) / 8 + 1]; // ERROR_BUFFER_OVERFLOW: `size` is what it needs
            continue;
        }
        if code != 0 {
            return None;
        }
        let mut next = first.cast_const();
        // SAFETY: Windows linked these structures inside `buffer`, which is
        // neither moved nor changed while they are walked; a null ends the list.
        while let Some(adapter) = unsafe { next.as_ref() } {
            if adapter.IfType == IF_TYPE_IEEE80211 && adapter.OperStatus == IfOperStatusUp {
                let gateway = unsafe { adapter.FirstGatewayAddress.as_ref() };
                if let Some(ip) = ipv4(&adapter.Dhcpv4Server).or_else(|| ipv4(&gateway?.Address)) {
                    return Some(ip);
                }
            }
            next = adapter.Next;
        }
        return None;
    }
    None
}

#[cfg(not(any(target_os = "macos", windows)))]
pub fn current() -> Option<Ipv4Addr> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_wifi_port_and_nothing_else() {
        let ports = "\nHardware Port: Ethernet Adapter (en3)\nDevice: en3\nEthernet Address: 02:00:00:00:00:01\n\nHardware Port: Wi-Fi\nDevice: en0\nEthernet Address: 02:00:00:00:00:02\n";
        assert_eq!(wifi_port(ports), Some("en0"));
        assert_eq!(wifi_port("Hardware Port: Ethernet\nDevice: en3\n"), None);
        assert_eq!(wifi_port("Hardware Port: Wi-Fi\n"), None);
        assert_eq!(wifi_port("Hardware Port: Wi-Fi\nDevice: en0 -x\n"), None);
    }

    #[test]
    fn only_private_addresses_are_usable() {
        for ip in ["192.168.1.2", "10.0.0.1", "172.16.4.4", "169.254.3.3"] {
            assert!(usable(ip.parse().unwrap()).is_some(), "{ip}");
        }
        for ip in ["8.8.8.8", "127.0.0.1", "0.0.0.0", "255.255.255.255", "224.0.0.251", "100.100.100.100"] {
            assert!(usable(ip.parse().unwrap()).is_none(), "{ip}");
        }
    }
}
