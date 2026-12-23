//! Resolve once per hop. Only a checked socket address reaches TCP.

use nix::{ifaddrs::getifaddrs, sys::socket::SockaddrStorage};
use std::net::{IpAddr, SocketAddr};
use tokio::net::{TcpStream, lookup_host};

use crate::Error;

fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => !matches!(
            v4.octets(),
            [0 | 10 | 127 | 224..=255, ..] |
            [100,64..=127,..] | [169,254,..] | [172,16..=31,..] |
            [192,0,0 | 2,_] | [192,88,99,_] | [192,168,..] |
            [198,18 | 19,..] | [198,51,100,_] | [203,0,113,_] |
            // The platform virtual address on Azure.
            [168,63,129,16]
        ),
        // Accept global unicast, excluding special assignments, transition
        // mechanisms and documentation. This also excludes mapped addresses.
        IpAddr::V6(v6) => {
            let [a, b, ..] = v6.segments();
            (0x2000..=0x3fff).contains(&a)
                && !matches!(
                    (a, b),
                    (0x2001, 0..=0x1ff | 0xdb8) | (0x2002, _) | (0x3fff, 0..=0xfff)
                )
        }
    }
}

fn local(ip: IpAddr, addr: &SockaddrStorage, mask: Option<&SockaddrStorage>) -> bool {
    match ip {
        IpAddr::V4(ip) => addr.as_sockaddr_in().is_some_and(|a| {
            let mask = mask
                .and_then(SockaddrStorage::as_sockaddr_in)
                .map(|m| m.ip().to_bits())
                .filter(|m| *m != 0)
                .unwrap_or(u32::MAX);
            (ip.to_bits() ^ a.ip().to_bits()) & mask == 0
        }),
        IpAddr::V6(ip) => addr.as_sockaddr_in6().is_some_and(|a| {
            let mask = mask
                .and_then(SockaddrStorage::as_sockaddr_in6)
                .map(|m| m.ip().to_bits())
                .filter(|m| *m != 0)
                .unwrap_or(u128::MAX);
            (ip.to_bits() ^ a.ip().to_bits()) & (mask & (u128::MAX << 64)) == 0
        }),
    }
}

pub(crate) trait Network: Sync {
    fn resolve(
        &self,
        host: &str,
        port: u16,
    ) -> impl Future<Output = Result<Vec<SocketAddr>, Error>> + Send;
    fn connect(&self, address: SocketAddr)
    -> impl Future<Output = Result<TcpStream, Error>> + Send;

    /// The one address a request to `host` may dial.
    fn address(
        &self,
        host: &str,
        port: u16,
    ) -> impl Future<Output = Result<SocketAddr, Error>> + Send
    where
        Self: Sized,
    {
        checked(self, host, port)
    }
}

/// This machine, for a service that its operator runs beside the harness.
/// It dials the literal IPv4 loopback address and resolves no name.
pub(crate) struct Loopback;

impl Network for Loopback {
    async fn resolve(&self, _: &str, _: u16) -> Result<Vec<SocketAddr>, Error> {
        Err(Error::Blocked)
    }

    async fn connect(&self, address: SocketAddr) -> Result<TcpStream, Error> {
        Internet.connect(address).await
    }

    async fn address(&self, host: &str, port: u16) -> Result<SocketAddr, Error> {
        if host != "127.0.0.1" {
            return Err(Error::Blocked);
        }
        Ok(SocketAddr::from(([127, 0, 0, 1], port)))
    }
}

pub(crate) struct Internet;

impl Network for Internet {
    async fn resolve(&self, host: &str, port: u16) -> Result<Vec<SocketAddr>, Error> {
        // An absolute DNS name avoids sending a search-suffix query.
        let addresses: Vec<_> = lookup_host((format!("{host}.").as_str(), port))
            .await
            .map_err(|_| Error::Network)?
            .collect();
        Ok(addresses)
    }

    async fn connect(&self, address: SocketAddr) -> Result<TcpStream, Error> {
        TcpStream::connect(address)
            .await
            .map_err(|_| Error::Network)
    }
}

pub(crate) async fn checked(
    network: &impl Network,
    host: &str,
    port: u16,
) -> Result<SocketAddr, Error> {
    let addresses = match host.parse::<IpAddr>() {
        Ok(ip) => vec![SocketAddr::new(ip, port)],
        Err(_) => network.resolve(host, port).await?,
    };
    if addresses.is_empty()
        || addresses
            .iter()
            .any(|a| !public(a.ip()) || a.port() != port)
    {
        return Err(Error::Blocked);
    }
    for interface in getifaddrs().map_err(|_| Error::Network)? {
        if let Some(addr) = interface.address
            && addresses
                .iter()
                .any(|a| local(a.ip(), &addr, interface.netmask.as_ref()))
        {
            return Err(Error::Blocked);
        }
    }
    Ok(addresses[0])
}
