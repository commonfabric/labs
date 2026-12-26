//! A row server whose downloads reach one picture host in this process. The
//! host's name resolves to a public address, so every check on the address runs
//! as it does on a deployment, and no request leaves the machine (T-CLIENT-26).

use commonfabric_core_fetch::{Error, Hold, Network, Reply};
use commonfabric_core_server::{
    HostResult,
    compile::CompileMode,
    launch::{self, Options},
};
use std::{net::SocketAddr, sync::Arc};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

/// A black picture, 12 pixels wide and 10 high.
const PICTURE: &[u8] =
    b"\x89\x50\x4e\x47\x0d\x0a\x1a\x0a\x00\x00\x00\x0d\x49\x48\x44\x52\x00\x00\x00\
    \x0c\x00\x00\x00\x0a\x01\x00\x00\x00\x00\xa8\x57\x82\x57\x00\x00\x00\x0b\x49\
    \x44\x41\x54\x78\xda\x63\x60\xc0\x07\x00\x00\x1e\x00\x01\x65\x59\x9e\x71\x00\
    \x00\x00\x00\x49\x45\x4e\x44\xae\x42\x60\x82";

/// Connects every checked address to the picture host.
struct Outside(SocketAddr);

impl Network for Outside {
    fn resolve<'a>(&'a self, host: &'a str, port: u16, _: Hold) -> Reply<'a, Vec<SocketAddr>> {
        Box::pin(async move {
            match host {
                "pictures.example" => Ok(vec![SocketAddr::from(([93, 184, 216, 34], port))]),
                _ => Err(Error::Network),
            }
        })
    }

    fn connect(&self, _: SocketAddr) -> Reply<'_, TcpStream> {
        Box::pin(async { TcpStream::connect(self.0).await.map_err(|_| Error::Network) })
    }
}

/// Answers every request with the picture.
async fn show(listener: TcpListener) -> std::io::Result<()> {
    loop {
        let (mut stream, _) = listener.accept().await?;
        let mut request = vec![];
        while !request.ends_with(b"\r\n\r\n") {
            request.push(stream.read_u8().await?);
        }
        let header = b"HTTP/1.1 200 OK\r\nContent-Type: image/png\r\n\r\n";
        stream.write_all(&[header, PICTURE].concat()).await?;
    }
}

fn main() -> HostResult<()> {
    // SAFETY: startup is single-threaded, before SQLite or Tokio starts.
    unsafe {
        commonfabric_core_store::binding::configure_sqlite()?;
    }
    let config = std::env::args_os().next_back().unwrap();
    launch::runtime()?.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let network = Arc::new(Outside(listener.local_addr()?));
        tokio::spawn(show(listener));
        let options = Options {
            compile_mode: Some(CompileMode::InProcess),
            network: Some(network),
            ..Default::default()
        };
        launch::serve(config.into(), options, None).await
    })
}
