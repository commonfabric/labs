//! Open an engine with an address in its signed session handshake.

use super::{
    exchange,
    socket::{Socket, key},
};
use commonfabric_core_abi::session::{ClientKind, Control, CoreSupport, FIRST_VIEW, Open};
use commonfabric_core_identity::session_anchor;
use commonfabric_core_protocol::{
    interaction::Session,
    wire::{Reader, Writer},
};
use commonfabric_core_server::{auth::PROTOCOL, lifecycle::open_proof};
use futures_util::StreamExt;
use std::net::SocketAddr;
use tokio_tungstenite::{connect_async, tungstenite::client::IntoClientRequest};

pub(super) fn engine_kind() -> ClientKind {
    ClientKind::Engine(CoreSupport {
        formats: vec![1],
        profiles: vec![commonfabric_core_verify::BOOTSTRAP_EXECUTION_PROFILE.0],
    })
}

pub(super) async fn open(
    addr: SocketAddr,
    instance: [u8; 32],
    kind: ClientKind,
    signer: u8,
    addresses: &[&[u8]],
) -> (Socket, Control) {
    open_at(addr, instance, kind, signer, addresses, None).await
}

/// Opens a session with a page's time beside its address.
pub(super) async fn open_at(
    addr: SocketAddr,
    instance: [u8; 32],
    kind: ClientKind,
    signer: u8,
    addresses: &[&[u8]],
    time: Option<&[u8]>,
) -> (Socket, Control) {
    let mut request = format!("ws://{addr}/ws").into_client_request().unwrap();
    request
        .headers_mut()
        .insert("sec-websocket-protocol", PROTOCOL.parse().unwrap());
    let (inner, _) = connect_async(request).await.unwrap();
    let mut s = Socket { inner, instance };
    let Some(Control::Challenge {
        identity,
        nonce,
        requires: mut understands,
        ..
    }) = Control::decode(&s.next().await.unwrap().unwrap().into_data())
    else {
        panic!()
    };
    let signature = open_proof(&key(signer), &nonce, &identity, &addr.to_string()).unwrap();
    let mut requires = vec!["base".into()];
    let client_nonce = [1; 16];
    if !addresses.is_empty() {
        understands.extend([FIRST_VIEW.into(), "d52".into()]);
        requires.push("d52-compact".into());
    }
    let open = Control::Open(Open {
        kind,
        understands,
        requires,
        client_nonce,
        keys: vec![],
        signing_key: key(signer).public_key().to_vec(),
        signature,
        chain: vec![],
        scope: None,
        client: None,
    });
    let mut bytes = open.encode().unwrap();
    if addresses.is_empty() {
        let reply = Control::decode(&exchange(&mut s, bytes).await).unwrap();
        return (s, reply);
    }
    let binding = Session {
        session_slot: 0,
        session_anchor: session_anchor(&identity, &nonce, &client_nonce, key(signer).public_key()),
        welcome: None,
    };
    bytes = binding.attach(&bytes).unwrap();
    let (tag, mut fields) = Reader::message(&bytes).unwrap();
    let mut writer = Writer::message(tag);
    writer
        .u32(fields.u32().unwrap() + (addresses.len() + time.iter().len()) as u32)
        .unwrap();
    writer.bytes(fields.remaining()).unwrap();
    for address in addresses {
        writer.byte(15).unwrap();
        writer.len(address.len()).unwrap();
        writer.bytes(address).unwrap();
    }
    if let Some(time) = time {
        writer.byte(17).unwrap();
        writer.len(time.len()).unwrap();
        writer.bytes(time).unwrap();
    }
    let response = exchange(&mut s, writer.finish_fields()).await;
    let reply = Control::decode(&response).unwrap();
    if matches!(reply, Control::Welcome { .. }) {
        assert_eq!(
            Session::decode(&response).unwrap().session_anchor,
            binding.session_anchor
        );
    }
    (s, reply)
}
