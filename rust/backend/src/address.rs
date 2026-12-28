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

/// Where a request comes from, as a key for [`crate::limit::take`]. One IPv6
/// customer usually has a whole /64, so that counts as one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address(String);

impl Address {
    fn new(ip: IpAddr) -> Self {
        Self(match ip.to_canonical() {
            IpAddr::V4(ip) => ip.to_string(),
            IpAddr::V6(ip) => {
                format!("{}/64", Ipv6Addr::from_bits(ip.to_bits() >> 64 << 64))
            }
        })
    }
    pub fn as_str(&self) -> &str {
        &self.0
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
            None => Self("unknown".into()),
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
        Address::new(proxies.client(peer.parse().unwrap(), &headers)).0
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
    fn a_wrong_list_stops_the_start() {
        for bad in ["proxy", "10.0.0.0/33", "0.0.0.0/0", "::/0", "10.0.0.1/x"] {
            assert!(Proxies::parse(bad).is_err(), "{bad}");
        }
        assert_eq!(Proxies::parse(" 10.0.0.1, ::1 ").unwrap().0.len(), 2);
    }
}
