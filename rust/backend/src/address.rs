//! Who is asking, for rate limits.
use crate::State;
use axum::{
    extract::{ConnectInfo, FromRequestParts},
    http::{HeaderMap, request::Parts},
};
use std::{
    convert::Infallible,
    net::{IpAddr, Ipv6Addr, SocketAddr},
};

/// The proxies that the operator listed in `AULORA_TRUSTED_PROXIES`, as
/// addresses or CIDR ranges. Only these may say whom they speak for.
#[derive(Clone, Debug, Default)]
pub struct Proxies(Vec<(u128, u32)>);

/// IPv4 as its mapped IPv6 address, so that one comparison serves both.
fn bits(ip: IpAddr) -> u128 {
    match ip {
        IpAddr::V4(ip) => ip.to_ipv6_mapped().to_bits(),
        IpAddr::V6(ip) => ip.to_bits(),
    }
}

/// Whether an address belongs to the public Internet. Whoever may tell the
/// server where to send something must not reach the network behind it.
pub(crate) fn is_public(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !(ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_multicast()
                || ip.is_documentation()
                || a == 0
                || a >= 240
                || (a == 100 && (64..128).contains(&b))
                || (a == 192 && b == 0 && c == 0)
                || is_metadata(IpAddr::V4(ip))
                || (a == 192 && b == 88 && c == 99)
                || (a == 198 && (18..20).contains(&b)))
        }
        IpAddr::V6(ip) => {
            let part = ip.segments();
            // NAT64 carries an IPv4 address in its last 32 bits.
            if part[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
                return is_public(IpAddr::V4((ip.to_bits() as u32).into()));
            }
            // Only 2000::/3 is handed out. In it, 2001::/23 is for protocols,
            // 2001:db8::/32 and 3fff::/20 for documents, and 2002::/16 wraps IPv4.
            part[0] & 0xe000 == 0x2000
                && !(part[0] == 0x2001 && (part[1] < 0x200 || part[1] == 0xdb8))
                && part[0] != 0x2002
                && !(part[0] == 0x3fff && part[1] < 0x1000)
        }
    }
}

/// Where clouds hand out the keys of a machine to whoever asks from it. Most of
/// these are link-local, and the ones in this list aren't.
fn is_metadata(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => [[100, 100, 100, 200], [168, 63, 129, 16]].contains(&ip.octets()),
        IpAddr::V6(ip) => ip.segments() == [0xfd00, 0xec2, 0, 0, 0, 0, 0, 0x254],
    }
}

/// Whether an address is in a private network or on this machine. Link-local
/// ones aren't meant, because clouds keep their credentials there.
pub(crate) fn is_local(ip: IpAddr) -> bool {
    let ip = ip.to_canonical();
    !is_metadata(ip)
        && match ip {
            IpAddr::V4(ip) => {
                let [a, b, ..] = ip.octets();
                ip.is_private() || ip.is_loopback() || (a == 100 && (64..128).contains(&b))
            }
            IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local(),
        }
}

impl Proxies {
    pub fn parse(list: &str) -> anyhow::Result<Self> {
        list.split([',', ' '])
            .filter(|entry| !entry.is_empty())
            .map(|entry| {
                Self::entry(entry).ok_or_else(|| {
                    anyhow::anyhow!("AULORA_TRUSTED_PROXIES has an invalid entry: {entry}")
                })
            })
            .collect::<anyhow::Result<_>>()
            .map(Self)
    }

    fn entry(entry: &str) -> Option<(u128, u32)> {
        let (ip, length) = match entry.split_once('/') {
            Some((ip, length)) => (ip, Some(length.parse::<u32>().ok()?)),
            None => (entry, None),
        };
        let ip: IpAddr = ip.parse().ok()?;
        let width = if ip.is_ipv4() { 32 } else { 128 };
        let length = length.unwrap_or(width);
        // An empty prefix would trust the whole Internet.
        (1..=width)
            .contains(&length)
            .then(|| (bits(ip), length + 128 - width))
    }

    fn contains(&self, ip: IpAddr) -> bool {
        self.0
            .iter()
            .any(|&(network, length)| (bits(ip) ^ network) >> (128 - length) == 0)
    }

    /// The nearest address that isn't a listed proxy. Each proxy adds the
    /// address that it saw on the right, and everything further left than the
    /// first unlisted address is only what that client wrote.
    fn client(&self, peer: IpAddr, headers: &HeaderMap) -> IpAddr {
        let mut client = peer;
        let hops: Vec<&str> = headers
            .get_all("x-forwarded-for")
            .iter()
            .flat_map(|value| value.to_str().unwrap_or("?").split(','))
            .collect();
        for hop in hops.into_iter().rev() {
            if !self.contains(client) {
                break;
            }
            let Ok(ip) = hop.trim().parse() else {
                break;
            };
            client = ip;
        }
        client
    }
}

/// The networks around an IPv6 address, and how many times as much as one place each
/// of them may do. A place has a /64. But whoever asks a provider gets a /56 or a /48,
/// and those are 256 and 65,536 places. The /56 has less than the /48, so that one
/// customer can't use up what the neighbours share.
const NETWORKS: [(u32, u32); 3] = [(64, 1), (56, 2), (48, 4)];

/// Where a request comes from, for [`crate::limit::take_from`] and the places in `seats`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address(Vec<(String, u32)>);

impl Address {
    pub(crate) fn new(ip: IpAddr) -> Self {
        Self(match ip.to_canonical() {
            IpAddr::V4(ip) => vec![(ip.to_string(), 1)],
            IpAddr::V6(ip) => NETWORKS
                .into_iter()
                .map(|(length, times)| {
                    let rest = 128 - length;
                    let network = Ipv6Addr::from_bits(ip.to_bits() >> rest << rest);
                    (format!("{network}/{length}"), times)
                })
                .collect(),
        })
    }

    /// The nearest network alone. A limit needs all of [`Self::networks`].
    pub fn as_str(&self) -> &str {
        &self.0[0].0
    }

    /// Every network that this address counts for, from the nearest to the widest, and
    /// how many times the limit of one place it has.
    pub(crate) fn networks(&self) -> impl Iterator<Item = (&str, u32)> {
        self.0
            .iter()
            .map(|(network, times)| (network.as_str(), *times))
    }
}

impl FromRequestParts<State> for Address {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, state: &State) -> Result<Self, Infallible> {
        // Missing only if a program serves the router without connection info.
        // Then everyone shares one key, which is strict and not unsafe.
        Ok(match parts.extensions.get::<ConnectInfo<SocketAddr>>() {
            Some(ConnectInfo(peer)) => {
                let proxies = &state.settings().proxies;
                Self::new(proxies.client(peer.ip(), &parts.headers))
            }
            None => Self(vec![("unknown".into(), 1)]),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client(proxies: &str, peer: &str, forwarded: &[&str]) -> String {
        let mut headers = HeaderMap::new();
        for value in forwarded {
            headers.append("x-forwarded-for", value.parse().unwrap());
        }
        let proxies = Proxies::parse(proxies).unwrap();
        let address = Address::new(proxies.client(peer.parse().unwrap(), &headers));
        address.as_str().to_owned()
    }

    #[test]
    fn only_a_listed_proxy_is_believed() {
        assert_eq!(client("", "10.0.0.2", &["9.9.9.9"]), "10.0.0.2");
        assert_eq!(client("10.0.0.1", "10.0.0.2", &["9.9.9.9"]), "10.0.0.2");
        assert_eq!(client("10.0.0.0/8", "10.0.0.2", &["9.9.9.9"]), "9.9.9.9");
        assert_eq!(client("10.0.0.0/8", "10.0.0.2", &[]), "10.0.0.2");
    }

    #[test]
    fn what_the_client_wrote_itself_is_ignored() {
        let two = "10.0.0.0/8";
        assert_eq!(client(two, "10.0.0.2", &["1.1.1.1, 9.9.9.9"]), "9.9.9.9");
        assert_eq!(client(two, "10.0.0.2", &["1.1.1.1", "9.9.9.9"]), "9.9.9.9");
        // Through two listed proxies.
        let hops = ["1.1.1.1, 9.9.9.9, 10.0.0.3"];
        assert_eq!(client(two, "10.0.0.2", &hops), "9.9.9.9");
        // Nothing behind an unreadable hop can be believed.
        let hops = ["1.1.1.1, junk"];
        assert_eq!(client(two, "10.0.0.2", &hops), "10.0.0.2");
    }

    #[test]
    fn addresses_are_grouped() {
        assert_eq!(client("", "2001:db8:1:2:3::4", &[]), "2001:db8:1:2::/64");
        assert_eq!(client("", "::ffff:9.9.9.9", &[]), "9.9.9.9");
        let mapped = client("127.0.0.1", "::ffff:127.0.0.1", &["9.9.9.9"]);
        assert_eq!(mapped, "9.9.9.9");
        assert_eq!(client("fd00::/8", "fd00::1", &["9.9.9.9"]), "9.9.9.9");
        assert_eq!(client("fd00::/8", "fe00::1", &["9.9.9.9"]), "fe00::/64");
    }

    #[test]
    fn many_places_of_one_network_count_together() {
        let networks = |ip: &str| {
            let address = Address::new(ip.parse().unwrap());
            let all = address
                .networks()
                .map(|(network, times)| (network.to_owned(), times));
            all.collect::<Vec<_>>()
        };
        let one = networks("2001:db8:1:203::4");
        let expected = [
            ("2001:db8:1:203::/64", 1),
            ("2001:db8:1:200::/56", 2),
            ("2001:db8:1::/48", 4),
        ];
        assert_eq!(
            one,
            expected.map(|(network, times)| (network.to_owned(), times))
        );
        // Another place, another customer, and another network altogether.
        let shared = |ip: &str| {
            networks(ip)
                .iter()
                .filter(|network| one.contains(network))
                .count()
        };
        assert_eq!(shared("2001:db8:1:203:ffff::1"), 3);
        assert_eq!(shared("2001:db8:1:2ff::1"), 2);
        assert_eq!(shared("2001:db8:1:300::1"), 1);
        assert_eq!(shared("2001:db8:2:203::4"), 0);
        // An IPv4 address is one, however it is written.
        assert_eq!(networks("9.9.9.9"), [("9.9.9.9".to_owned(), 1)]);
        assert_eq!(networks("::ffff:9.9.9.9"), networks("9.9.9.9"));
    }

    #[test]
    fn only_the_internet_is_public() {
        for ip in [
            "9.9.9.9",
            "172.32.0.1",
            "100.63.0.1",
            "2620:fe::9",
            "::ffff:9.9.9.9",
        ] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
        assert!(is_public("64:ff9b::909:909".parse().unwrap()));
        for ip in [
            "0.0.0.0",
            "10.0.0.1",
            "100.64.0.1",
            "127.0.0.1",
            "169.254.169.254",
            "172.16.0.1",
            "192.0.0.8",
            "192.0.2.1",
            "192.88.99.1",
            "192.168.1.1",
            "198.18.0.1",
            "224.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "::ffff:127.0.0.1",
            "64:ff9b::a00:1",
            "64:ff9b:1::1",
            "2001::1",
            "2001:db8::1",
            "2002:a00:1::1",
            "3fff::1",
            "fd00::1",
            "fe80::1",
            "ff02::1",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn a_home_network_is_local_and_the_metadata_service_is_not() {
        for ip in [
            "10.0.0.1",
            "192.168.1.20",
            "127.0.0.1",
            "100.64.0.1",
            "::1",
            "::ffff:10.0.0.1",
            "fd00::1",
        ] {
            assert!(is_local(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["9.9.9.9", "0.0.0.0", "2620:fe::9"] {
            assert!(!is_local(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "169.254.169.254",
            "::ffff:169.254.169.254",
            "64:ff9b::a9fe:a9fe",
            "100.100.100.200",
            "168.63.129.16",
            "192.0.0.192",
            "fe80::1",
            "fd00:ec2::254",
        ] {
            let ip = ip.parse().unwrap();
            assert!(!is_local(ip) && !is_public(ip), "{ip}");
        }
    }

    #[test]
    fn a_wrong_list_stops_the_start() {
        for bad in ["proxy", "10.0.0.0/33", "0.0.0.0/0", "::/0", "10.0.0.1/x"] {
            assert!(Proxies::parse(bad).is_err(), "{bad}");
        }
        assert_eq!(Proxies::parse(" 10.0.0.1, ::1 ").unwrap().0.len(), 2);
    }
}
