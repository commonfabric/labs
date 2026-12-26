use super::*;
use std::{collections::VecDeque, net::SocketAddr, sync::Mutex};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

const URL: &str = "http://bread.example/loaf";
const PUBLIC: &str = "93.184.216.34";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\nloaf";

/// Answers lookups in order, and connects every checked address to one listener.
struct Stub {
    answers: Mutex<VecDeque<Vec<&'static str>>>,
    connects: Mutex<Vec<SocketAddr>>,
    listener: TcpListener,
}

impl Network for Stub {
    fn resolve<'a>(&'a self, _: &'a str, port: u16, _: Hold) -> Reply<'a, Vec<SocketAddr>> {
        let answers = self.answers.lock().unwrap().pop_front().unwrap();
        let addresses = answers
            .iter()
            .map(|ip| SocketAddr::new(ip.parse().unwrap(), port))
            .collect();
        Box::pin(async { Ok(addresses) })
    }

    fn connect(&self, address: SocketAddr) -> Reply<'_, TcpStream> {
        self.connects.lock().unwrap().push(address);
        Box::pin(async {
            Ok(TcpStream::connect(self.listener.local_addr().unwrap())
                .await
                .unwrap())
        })
    }
}

/// Reads `URL` as a picture. Each reply answers one connection.
async fn read(
    answers: &[&[&'static str]],
    replies: &[&[u8]],
    max: usize,
) -> (Result<Picture, Error>, usize) {
    let stub = Stub {
        answers: Mutex::new(answers.iter().map(|a| a.to_vec()).collect()),
        connects: Default::default(),
        listener: TcpListener::bind("127.0.0.1:0").await.unwrap(),
    };
    let serve = async {
        for reply in replies {
            let (mut stream, _) = stub.listener.accept().await.unwrap();
            let mut request = vec![];
            while !request.ends_with(b"\r\n\r\n") {
                request.push(stream.read_u8().await.unwrap());
            }
            let request = String::from_utf8(request).unwrap().to_lowercase();
            assert!(request.contains("\r\nuser-agent: common-fabric\r\n"));
            for header in ["authorization:", "cookie:", "referer:"] {
                assert!(!request.contains(header), "{request}");
            }
            stream.write_all(reply).await.unwrap();
        }
        std::future::pending().await
    };
    // The host stops once the client has its result, so that a client that
    // fails before it connects does not leave the host waiting.
    let result = tokio::select! {
        result = picture(&stub, URL, max, Arc::new(())) => result,
        never = serve => never,
    };
    let connects = stub.connects.lock().unwrap().len();
    (result, connects)
}

fn reply(media: &str, bytes: &[u8]) -> Vec<u8> {
    [
        format!("HTTP/1.1 200 OK\r\nContent-Type: {media}\r\n\r\n").as_bytes(),
        bytes,
    ]
    .concat()
}

#[tokio::test]
async fn a_picture_is_named_by_its_bytes() {
    for (bytes, media) in [
        (PNG, "image/png"),
        (b"\xff\xd8\xff\xe0loaf", "image/jpeg"),
        (b"GIF89aloaf", "image/gif"),
        (b"RIFF\x04\0\0\0WEBPloaf", "image/webp"),
    ] {
        let (result, _) = read(&[&[PUBLIC]], &[&reply("text/plain", bytes)], 100).await;
        let picture = result.unwrap();
        assert_eq!(picture.media, media);
        assert_eq!(picture.bytes, bytes);
    }
    let bare = [b"HTTP/1.1 200 OK\r\n\r\n", PNG].concat();
    let (result, _) = read(&[&[PUBLIC]], &[&bare], 100).await;
    assert_eq!(result.unwrap().media, "image/png");
    for bytes in [
        b"<svg xmlns='http://www.w3.org/2000/svg'/>".as_slice(),
        b"<!doctype html>",
        b"",
    ] {
        let (result, _) = read(&[&[PUBLIC]], &[&reply("image/png", bytes)], 100).await;
        assert_eq!(result.unwrap_err(), Error::Type);
    }
}

#[tokio::test]
async fn a_private_address_is_refused_at_first_and_after_a_redirect() {
    for ip in ["127.0.0.1", "10.0.0.1", "169.254.169.254", "::1"] {
        let (result, connects) = read(&[&[PUBLIC, ip]], &[], 100).await;
        assert_eq!((result.unwrap_err(), connects), (Error::Blocked, 0));
    }
    for location in ["http://127.0.0.1/loaf", "http://pantry.example/loaf"] {
        let redirect = format!("HTTP/1.1 302 Found\r\nLocation: {location}\r\n\r\n");
        let (result, connects) =
            read(&[&[PUBLIC], &["10.0.0.1"]], &[redirect.as_bytes()], 100).await;
        assert_eq!((result.unwrap_err(), connects), (Error::Blocked, 1));
    }
}

#[tokio::test]
async fn a_picture_over_the_bound_or_with_an_error_status_is_refused() {
    let whole = reply("image/png", PNG);
    assert!(read(&[&[PUBLIC]], &[&whole], PNG.len()).await.0.is_ok());
    let (result, _) = read(&[&[PUBLIC]], &[&whole], PNG.len() - 1).await;
    assert_eq!(result.unwrap_err(), Error::Size);
    let missing = [b"HTTP/1.1 404 No\r\nContent-Type: image/png\r\n\r\n", PNG].concat();
    let packed = b"HTTP/1.1 404 No\r\nContent-Encoding: gzip\r\n\r\n";
    // The status decides before the size and the encoding do.
    for (missing, max) in [(missing.as_slice(), 100), (&missing, 1), (packed, 100)] {
        let (result, _) = read(&[&[PUBLIC]], &[missing], max).await;
        assert_eq!(result.unwrap_err(), Error::Network);
    }
}

#[tokio::test]
async fn a_read_from_settings_names_the_client_and_returns_other_statuses_without_a_body() {
    let stub = Stub {
        answers: Mutex::new(vec![vec![PUBLIC]; 3].into()),
        connects: Default::default(),
        listener: TcpListener::bind("127.0.0.1:0").await.unwrap(),
    };
    for (reply, expected) in [
        (
            "200 OK\r\nContent-Type: application/octet-stream\r\n\r\n\0\u{1}",
            (200, b"\0\x01".to_vec()),
        ),
        (
            "301 Moved Permanently\r\nLocation: http://127.0.0.1/\r\n\r\nmoved",
            (301, vec![]),
        ),
        (
            "403 Forbidden\r\nContent-Length: 9\r\n\r\nToo often",
            (403, vec![]),
        ),
    ] {
        let serve = async {
            let (mut stream, _) = stub.listener.accept().await.unwrap();
            let mut head = vec![];
            while !head.ends_with(b"\r\n\r\n") {
                head.push(stream.read_u8().await.unwrap());
            }
            let head = String::from_utf8(head).unwrap().to_lowercase();
            assert!(head.contains("accept: text/plain\r\n"));
            assert!(head.contains("user-agent: loaf-client\r\n"));
            stream
                .write_all(format!("HTTP/1.1 {reply}").as_bytes())
                .await
                .unwrap();
        };
        let (read, ()) = tokio::join!(
            http::read(&stub, URL, "loaf-client", "text/plain", 2, Reach::Internet),
            serve
        );
        assert_eq!(read.unwrap(), expected);
    }
}

#[tokio::test]
async fn a_read_from_settings_stays_within_its_reach() {
    for url in [
        "http://example.org/",
        "https://127.0.0.1/",
        "https://localhost/",
        "https://169.254.169.254/",
        "https://user@example.org/",
    ] {
        assert_eq!(
            crate::read(url, "loaf-client", "text/plain", 1, Reach::Internet).await,
            Err(Error::Blocked),
            "{url}"
        );
    }
    for url in [
        "https://127.0.0.1/",
        "http://localhost:80/",
        "http://10.0.0.1:80/",
        "http://127.0.0.1:80@example.org/",
        "http://127.0.0.1:0/",
    ] {
        assert_eq!(
            crate::read(url, "loaf-client", "text/plain", 1, Reach::Loopback).await,
            Err(Error::Blocked),
            "{url}"
        );
    }
}

#[tokio::test]
async fn a_loopback_service_is_read_within_the_callers_bound() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/loaves", listener.local_addr().unwrap());
    for (reply, expected) in [
        (
            "200 OK\r\nContent-Length: 3\r\n\r\nrye",
            Ok((200, b"rye".to_vec())),
        ),
        ("200 OK\r\nContent-Length: 4\r\n\r\nryes", Err(Error::Size)),
        (
            "404 Not Found\r\nContent-Length: 0\r\n\r\n",
            Ok((404, vec![])),
        ),
        ("not a status\r\n\r\n", Err(Error::Network)),
    ] {
        let serve = async {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut head = vec![];
            while !head.ends_with(b"\r\n\r\n") {
                head.push(stream.read_u8().await.unwrap());
            }
            stream
                .write_all(format!("HTTP/1.1 {reply}").as_bytes())
                .await
                .unwrap();
        };
        let (read, ()) = tokio::join!(
            crate::read(&url, "loaf-client", "*/*", 3, Reach::Loopback),
            serve
        );
        assert_eq!(read, expected, "{reply}");
    }
    drop(listener);
    let gone = crate::read(&url, "loaf-client", "*/*", 3, Reach::Loopback).await;
    assert_eq!(gone, Err(Error::Network));
}
