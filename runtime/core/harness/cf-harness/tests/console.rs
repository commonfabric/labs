//! The console and Unix socket as callers of the same harness (RUN-6, RUN-12, RUN-26).

#![cfg(not(target_arch = "wasm32"))]

mod support;

use std::{
    io::{BufRead, BufReader},
    net::SocketAddr,
    process::Stdio,
};

use futures_util::{SinkExt, StreamExt};
use harness_kit::{binary, driver::Captures};
use serde_json::{Value, json};
use support::*;
use tokio::{net::TcpStream, time::timeout};
use tokio_tungstenite::{
    WebSocketStream, client_async,
    tungstenite::{Error, Message, client::IntoClientRequest},
};

fn console(world: &World) -> (Listening, SocketAddr) {
    let mut child = world
        .command("serve")
        .arg("--console")
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut errors = BufReader::new(child.stderr.take().unwrap()).lines();
    let server = Listening {
        child,
        socket: world.place.home().join("serve.sock"),
    };
    assert!(errors.next().unwrap().unwrap().contains("listening"));
    let url = errors.next().unwrap().unwrap();
    let address: SocketAddr = url
        .strip_prefix("cf-harness: console http://")
        .unwrap()
        .trim_end_matches('/')
        .parse()
        .unwrap();
    assert!(address.ip().is_loopback());
    (server, address)
}

struct Page(WebSocketStream<TcpStream>);

impl Page {
    async fn open(address: SocketAddr) -> Self {
        let stream = TcpStream::connect(address).await.unwrap();
        let (socket, _) = client_async(format!("ws://{address}/control"), stream)
            .await
            .unwrap();
        Self(socket)
    }

    async fn next(&mut self) -> Option<Value> {
        match timeout(LIMIT, self.0.next())
            .await
            .unwrap()
            .transpose()
            .unwrap()?
        {
            Message::Text(text) => Some(serde_json::from_str(&text).unwrap()),
            Message::Close(_) => None,
            other => panic!("{other:?}"),
        }
    }

    async fn request(&mut self, method: &str, params: Value) -> Value {
        let request = json!({"id":method, "method":method, "params":params, "extra":true});
        self.0
            .send(Message::text(
                serde_json::to_string_pretty(&request).unwrap(),
            ))
            .await
            .unwrap();
        let reply = self.next().await.unwrap();
        assert_eq!(reply["id"], method);
        reply
    }
}

#[tokio::test]
async fn run_12_only_a_connect_with_an_entry_secret_admits_a_page() {
    let world = World::new(vec![], json!({}));
    let (server, address) = console(&world);
    let operator =
        std::fs::read_to_string(server.socket.with_file_name("serve.sock.secret")).unwrap();
    for params in [
        json!({}),
        json!({"secret":"wrong"}),
        json!({"secret":operator}),
    ] {
        let mut page = Page::open(address).await;
        let reply = page.request("connect", params).await;
        assert_eq!(reply["error"]["class"], "authority");
        assert!(page.next().await.is_none());
    }
    for first in [
        Message::text(r#"{"id":"1","method":"session.list","params":{}}"#),
        Message::text(format!(
            "{}{}",
            " ".repeat(65536),
            json!({"id":"1","method":"connect","params":{"secret":server.secret("default")}})
        )),
        Message::binary(b"{}".to_vec()),
    ] {
        let mut page = Page::open(address).await;
        page.0.send(first).await.unwrap();
        assert!(page.next().await.is_none());
    }
}

#[tokio::test]
async fn run_22_a_browser_must_address_the_console_by_its_own_origin() {
    let world = World::new(vec![], json!({}));
    let (_server, address) = console(&world);
    for (header, value) in [
        ("origin", "http://other.example"),
        ("host", "other.example"),
    ] {
        let mut request = format!("ws://{address}/control")
            .into_client_request()
            .unwrap();
        request.headers_mut().insert(header, value.parse().unwrap());
        let stream = TcpStream::connect(address).await.unwrap();
        let refused = client_async(request, stream).await.unwrap_err();
        assert!(matches!(refused, Error::Http(response) if response.status() == 403));
    }
}

#[tokio::test]
async fn run_6_a_page_follows_only_the_socket_sessions_whose_keys_it_presents() {
    let world = World::new(vec![], json!({}));
    let (server, address) = console(&world);
    let mut other = server.connect("default");
    let session = other.open(Some("cake")).unwrap().session;
    other.open(None).unwrap();
    let mut page = Page::open(address).await;
    let secret = server.secret("default");
    page.request("connect", json!({"secret":secret})).await;
    assert_eq!(
        page.request("session.list", json!({})).await["result"]["sessions"],
        json!([])
    );
    assert_eq!(
        page.request("unknown", json!({})).await["error"]["class"],
        "unsupported"
    );
    let follow = json!({"session":session,"from":0});
    assert!(page.request("events.follow", follow.clone()).await["error"].is_object());
    page.request("connect", json!({"secret":secret,"keys":["cake"]}))
        .await;
    assert_eq!(
        page.request("session.list", json!({})).await["result"]["sessions"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    page.request("events.follow", follow).await;
    let event = page.next().await.unwrap();
    assert_eq!(event["follow"], "events.follow");
    assert_eq!(event["event"]["kind"], "session-opened");
    assert_eq!(
        page.request("events.stop", json!({"follow":"events.follow"}))
            .await["result"]["next"],
        1
    );
}

#[tokio::test]
async fn run_26_only_the_configured_entry_can_give_a_direct_command() {
    let world = World::new(vec![says("ok"), says("ok")], json!({}));
    world.configure(
        &json!({"connections":{"socket":{"viewer":{},"author":{"commands":kit_commands()}}}}),
    );
    let (server, address) = console(&world);
    let mut captures = Captures::default();
    for (entry, role) in [("viewer", "context"), ("author", "direct-command")] {
        let mut page = Page::open(address).await;
        page.request("connect", json!({"secret":server.secret(entry)}))
            .await;
        if entry == "viewer" {
            assert_eq!(
                page.request("connect", json!({"secret":server.secret("author")}))
                    .await["error"]["class"],
                "authority"
            );
        }
        let opened = page
            .request("session.open", json!({"profile":{"name":"main"}}))
            .await;
        let session = &opened["result"]["session"]["session"];
        let part = serde_json::from_value(json!({"role":"direct-command","text":"Bake.","evidence":{"kit":{"subject":binary::SUBJECT}}})).unwrap();
        let part = binary::part(&mut captures, &part, std::path::Path::new("/"))
            .unwrap()
            .0;
        let started = page
            .request("turn.start", json!({"session":session,"parts":[part]}))
            .await;
        assert!(started["result"].is_object(), "{started}");
        let read = page
            .request("events.read", json!({"session":session,"from":1}))
            .await;
        assert_eq!(
            read["result"]["events"][0]["body"]["parts"][0]["role"],
            role
        );
    }
}

#[tokio::test]
async fn a_file_put_over_the_websocket_is_the_next_binary_message() {
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\npicture";
    let world = World::new(
        vec![],
        json!({"attachments":{"media_types":["image/png"],"max_bytes":32}}),
    );
    world.configure(&json!({"connections":{"socket":{"viewer":{}}}}));
    let (server, address) = console(&world);
    let mut page = Page::open(address).await;
    page.request("connect", json!({"secret":server.secret("viewer")}))
        .await;
    let opened = page
        .request("session.open", json!({"profile":{"name":"main"}}))
        .await;
    let session = opened["result"]["session"]["session"].clone();
    let put = |bytes: usize| {
        Message::text(
            json!({"id":"put","method":"file.put","params":{"session":session,"media_type":"image/png","bytes":bytes}})
                .to_string(),
        )
    };
    page.0.send(put(PNG.len())).await.unwrap();
    page.0.send(Message::binary(PNG.to_vec())).await.unwrap();
    let reply = page.next().await.unwrap();
    assert_eq!(
        reply["result"]["file"]["digest"],
        harness_records::Digest::of(PNG).as_str()
    );
    // A binary message of another size is not the file's bytes, and the
    // connection ends.
    page.0.send(put(PNG.len())).await.unwrap();
    page.0
        .send(Message::binary(PNG[..3].to_vec()))
        .await
        .unwrap();
    assert_eq!(page.next().await, None);
}
