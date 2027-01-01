//! Finding our own place in the local network.

use if_addrs::{IfAddr, get_if_addrs};
use std::net::{IpAddr, Ipv4Addr, UdpSocket};

/// Private or link-local, plus loopback for tests and emulators.
pub fn is_lan(ip: Ipv4Addr) -> bool {
    // 100.64/10 is what some home routers and phone hotspots hand out.
    let shared = ip.octets()[0] == 100 && ip.octets()[1] & 0xc0 == 64;
    ip.is_private() || ip.is_link_local() || ip.is_loopback() || shared
}

/// Addresses to put in the QR code, the one with the default route first.
pub fn local_addresses() -> Vec<Ipv4Addr> {
    // Connecting a UDP socket sends nothing; it only asks the routing table.
    // 192.0.2.1 is reserved for documentation.
    let default = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
        .and_then(|s| s.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).and_then(|()| s.local_addr()))
        .ok()
        .and_then(|a| if let IpAddr::V4(ip) = a.ip() { Some(ip) } else { None });
    let interfaces = get_if_addrs().unwrap_or_default().into_iter().filter_map(|interface| {
        let IfAddr::V4(addr) = interface.addr else { return None };
        Some((interface.name, addr.ip))
    });
    reachable(interfaces, default)
}

fn reachable(
    interfaces: impl IntoIterator<Item = (String, Ipv4Addr)>,
    default: Option<Ipv4Addr>,
) -> Vec<Ipv4Addr> {
    const VIRTUAL: [&str; 8] =
        ["vethernet", "vmware", "virtualbox", "wsl", "docker", "hyper-v", "tailscale", "zerotier"];
    const VIRTUAL_ON_LINUX: [&str; 11] =
        ["virbr", "vboxnet", "vmnet", "br-", "veth", "podman", "cni", "lxc", "tun", "tap", "wg"];
    let mut found: Vec<Ipv4Addr> = interfaces
        .into_iter()
        .filter(|(name, ip)| {
            let name = name.to_lowercase();
            // With a Hyper-V external switch, the real network is on a "vEthernet".
            let made_up = VIRTUAL.iter().any(|v| name.contains(v))
                || VIRTUAL_ON_LINUX.iter().any(|v| name.starts_with(v));
            let real = Some(*ip) == default || !made_up;
            real && is_lan(*ip) && !ip.is_loopback() && !ip.is_link_local()
        })
        .map(|(_, ip)| ip)
        .collect();
    found.sort_by_key(|ip| Some(*ip) != default);
    found.dedup();
    found.truncate(4);
    found
}

/// Broadcast address of every local network this device is in.
pub fn broadcast_addresses() -> Vec<Ipv4Addr> {
    let mut found: Vec<Ipv4Addr> = get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|interface| {
            let IfAddr::V4(addr) = interface.addr else { return None };
            // /31 and /32 are point-to-point links, usually mobile data.
            (!addr.ip.is_loopback() && is_lan(addr.ip) && addr.prefixlen < 31)
                .then(|| Ipv4Addr::from(u32::from(addr.ip) | !u32::from(addr.netmask)))
        })
        .collect();
    found.sort_unstable();
    found.dedup();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lan_ranges() {
        for ip in ["192.168.0.4", "10.1.2.3", "172.16.0.1", "169.254.1.1", "100.64.0.1", "127.0.0.1"] {
            assert!(is_lan(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["8.8.8.8", "172.32.0.1", "100.128.0.1", "255.255.255.255", "0.0.0.0", "224.0.0.1"] {
            assert!(!is_lan(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn virtual_adapters_are_left_out_unless_they_carry_the_network() {
        let [wsl, lan, public] = [[172, 20, 0, 1], [192, 168, 1, 20], [8, 8, 8, 8]].map(Ipv4Addr::from);
        let adapters =
            || [("vEthernet (WSL)", wsl), ("Ethernet", public), ("Wi-Fi", lan)].map(|(n, ip)| (n.into(), ip));
        assert_eq!(reachable(adapters(), Some(lan)), [lan]);
        assert_eq!(reachable(adapters(), None), [lan]);
        let on_linux = [("virbr0", wsl), ("br-1f2e", wsl), ("wlan0", lan)].map(|(n, ip)| (n.into(), ip));
        assert_eq!(reachable(on_linux, Some(lan)), [lan]);
        let bridged = [("Ethernet 2".into(), Ipv4Addr::LOCALHOST), ("vEthernet (External)".into(), lan)];
        assert_eq!(reachable(bridged, Some(lan)), [lan]);
    }

    #[test]
    fn listing_does_not_fail() {
        assert!(local_addresses().iter().all(|ip| is_lan(*ip)));
        broadcast_addresses();
    }
}
