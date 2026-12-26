//! Resolve once per hop. Only a checked socket address reaches TCP.

use nix::{ifaddrs::getifaddrs, sys::socket::SockaddrStorage};
use std::{
    any::Any,
    net::{IpAddr, SocketAddr, ToSocketAddrs},
    pin::Pin,
    sync::Arc,
};
use tokio::{net::TcpStream, task::spawn_blocking};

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

/// Resolves names and opens connections for [`crate::get`], which checks every
/// address between the two calls.
pub trait Network: Send + Sync {
    /// Returns every address of an absolute DNS name. A lookup that goes on
    /// after the future is dropped keeps `hold` until it ends.
    fn resolve<'a>(&'a self, host: &'a str, port: u16, hold: Hold) -> Reply<'a, Vec<SocketAddr>>;

    /// Connects to one address that passed the check.
    fn connect(&self, address: SocketAddr) -> Reply<'_, TcpStream>;
}

/// The pending result of a [`Network`] call.
pub type Reply<'a, T> = Pin<Box<dyn Future<Output = Result<T, Error>> + Send + 'a>>;

/// What the caller releases when a request ends, such as a place among the
/// requests it runs at once.
pub type Hold = Arc<dyn Any + Send + Sync>;

/// The network of this machine.
pub struct Internet;

impl Network for Internet {
    fn resolve<'a>(&'a self, host: &'a str, port: u16, hold: Hold) -> Reply<'a, Vec<SocketAddr>> {
        // An absolute DNS name avoids sending a search-suffix query.
        let host = format!("{host}.");
        Box::pin(async move {
            // The system's lookup cannot be stopped, so its thread has `hold`.
            spawn_blocking(move || {
                let addresses = (host.as_str(), port).to_socket_addrs().map(Vec::from_iter);
                drop(hold);
                addresses
            })
            .await
            .map_err(|_| Error::Network)?
            .map_err(|_| Error::Network)
        })
    }

    fn connect(&self, address: SocketAddr) -> Reply<'_, TcpStream> {
        Box::pin(async move {
            TcpStream::connect(address)
                .await
                .map_err(|_| Error::Network)
        })
    }
}

pub(crate) async fn checked(
    network: &dyn Network,
    host: &str,
    port: u16,
    hold: Hold,
) -> Result<SocketAddr, Error> {
    let addresses = match host.parse::<IpAddr>() {
        Ok(ip) => vec![SocketAddr::new(ip, port)],
        Err(_) => network.resolve(host, port, hold).await?,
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
