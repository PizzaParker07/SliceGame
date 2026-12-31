//! Bu bilgisayarın evdeki ağdaki adresi. Hiçbir yere paket gönderilmez.

use std::net::{IpAddr, Ipv4Addr, UdpSocket};

/// Bir ağ kartının IPv4 adresi.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Card {
    pub address: Ipv4Addr,
    pub prefix: u8,
    /// Büyük olan modeme daha büyük olasılıkla gider; eksiyse sanal karttır.
    pub rank: i32,
}

impl Card {
    /// Aynı yerel ağda mı?
    pub fn near(&self, other: Ipv4Addr) -> bool {
        let mask = u32::MAX
            .checked_shl(32 - u32::from(self.prefix.min(32)))
            .unwrap_or(0);
        (self.address.to_bits() ^ other.to_bits()) & mask == 0
    }
}

/// VPN, sanal makine ve kapsayıcı kartlarının adları.
fn virtual_name(name: &str) -> bool {
    let name = name.to_lowercase();
    let starts = [
        "docker",
        "br-",
        "veth",
        "virbr",
        "vmnet",
        "vboxnet",
        "tun",
        "tap",
        "utun",
        "wg",
        "zt",
        "tailscale",
        "ham",
        "ppp",
        "ipsec",
        "lxc",
        "lxd",
        "podman",
        "bridge",
        "feth",
    ];
    let holds = [
        "virtualbox",
        "vmware",
        "hyper-v",
        "vethernet",
        "wsl",
        "vpn",
        "wireguard",
        "wintun",
        "nordlynx",
        "tailscale",
        "zerotier",
        "hamachi",
        "radmin",
        "loopback",
        "tap-",
    ];
    starts.iter().any(|start| name.starts_with(start)) || holds.iter().any(|h| name.contains(h))
}

/// Sanal makine yazılımlarının kart numaraları.
fn virtual_mac(mac: [u8; 6]) -> bool {
    // Numarası olmayan kart noktadan noktaya bir tüneldir.
    mac == [0; 6]
        || matches!(
            mac,
            [0x02, 0x42, ..]
                | [0x00, 0x15, 0x5d, ..]
                | [0x00, 0x50, 0x56, ..]
                | [0x0a, 0x00, 0x27, ..]
                | [0x00, 0xff, ..]
        )
}

fn rank(name: &str, mac: [u8; 6], address: Ipv4Addr, prefix: u8, default: bool) -> i32 {
    let mut rank = 0;
    if default {
        rank += 5;
    }
    if address.is_private() {
        rank += 3;
    }
    if prefix >= 31 {
        rank -= 10;
    }
    if virtual_mac(mac) {
        rank -= 20;
    } else if virtual_name(name) {
        // Hyper-V, gerçek kartın adresini de `vEthernet` adıyla gösterir; numarası gerçektir.
        rank -= 7;
    }
    rank
}

/// Varsayılan yolun çıktığı adres. UDP `connect` yalnızca yol seçer, paket yollamaz.
fn default_route() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((Ipv4Addr::new(203, 0, 113, 1), 9)).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(address) => Some(address),
        IpAddr::V6(_) => None,
    }
}

/// Bütün kartlar, en olası olan önce.
pub fn cards() -> Vec<Card> {
    let default = default_route();
    let networks = sysinfo::Networks::new_with_refreshed_list();
    let mut cards = Vec::new();
    for (name, data) in networks.iter().flat_map(|all| all.iter()) {
        for network in data.ip_networks() {
            let IpAddr::V4(address) = network.addr else {
                continue;
            };
            if address.is_loopback() || address.is_link_local() || address.is_unspecified() {
                continue;
            }
            cards.push(Card {
                address,
                prefix: network.prefix,
                rank: rank(
                    &name.to_string_lossy(),
                    data.mac_address().0,
                    address,
                    network.prefix,
                    default == Some(address),
                ),
            });
        }
    }
    // Kartlar okunamıyorsa hiç yoktan iyidir.
    if cards.is_empty()
        && let Some(address) = default.filter(|a| a.is_private())
    {
        cards.push(Card {
            address,
            prefix: 24,
            rank: 0,
        });
    }
    cards.sort_by_key(|card| (-card.rank, card.address));
    cards
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_card_that_goes_to_the_router_wins() {
        let real = [0x3c, 0x22, 0xfb, 1, 2, 3];
        let home = Ipv4Addr::new(192, 168, 1, 20);
        let vpn = Ipv4Addr::new(10, 8, 0, 2);
        // VPN bütün trafiği üstlenmişken bile ev kartı öndedir.
        let wifi = rank("en0", real, home, 24, false);
        assert!(wifi > rank("utun4", [0; 6], vpn, 24, true));
        assert!(wifi > rank("OpenVPN TAP-Windows6", [0, 0xff, 1, 2, 3, 4], vpn, 24, true));
        assert!(
            wifi > rank(
                "docker0",
                [2, 0x42, 1, 2, 3, 4],
                Ipv4Addr::new(172, 17, 0, 1),
                16,
                false
            )
        );
        // Yalnız VPN varsa ev adresi yoktur; Hyper-V'nin dış anahtarı ise gerçek karttır.
        assert!(rank("wg0", [0; 6], vpn, 32, true) < 0);
        assert!(rank("vEthernet (External)", real, home, 24, true) >= 0);
        assert!(rank("vEthernet (WSL)", [0, 0x15, 0x5d, 1, 2, 3], home, 20, false) < 0);
    }

    #[test]
    fn neighbours_share_the_prefix() {
        let card = Card {
            address: Ipv4Addr::new(192, 168, 1, 20),
            prefix: 24,
            rank: 0,
        };
        assert!(card.near(Ipv4Addr::new(192, 168, 1, 1)));
        assert!(!card.near(Ipv4Addr::new(192, 168, 2, 1)));
        assert!(Card { prefix: 0, ..card }.near(Ipv4Addr::new(8, 8, 8, 8)));
    }
}
