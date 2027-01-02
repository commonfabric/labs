//! Open an engine with an address in its signed session handshake.

use super::{
    exchange,
    socket::{Socket, key},
};
use commonfabric_core_abi::session::{
    ClientKind, Control, CoreSupport, FIRST_DRAWING, FIRST_VIEW, Open,
};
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
    let fields = addresses.iter().map(|address| (15, *address));
    let features = [FIRST_VIEW, FIRST_DRAWING];
    open_with(
        addr,
        instance,
        kind,
        signer,
        &fields.collect::<Vec<_>>(),
        &features,
    )
    .await
}

/// Opens a session whose signed `open` ends with the given tagged fields. It
/// lists these features if there is a field.
pub(super) async fn open_with(
    addr: SocketAddr,
    instance: [u8; 32],
    kind: ClientKind,
    signer: u8,
    fields: &[(u8, &[u8])],
    features: &[&str],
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
    if matches!(kind, ClientKind::Engine(_)) {
        understands.push("parts".into());
    }
    let client_nonce = [1; 16];
    if !fields.is_empty() {
        understands.extend(features.iter().map(|name| name.to_string()));
        understands.push("d52".into());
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
    if fields.is_empty() {
        let reply = Control::decode(&exchange(&mut s, bytes).await).unwrap();
        return (s, reply);
    }
    let binding = Session {
        session_slot: 0,
        session_anchor: session_anchor(&identity, &nonce, &client_nonce, key(signer).public_key()),
        welcome: None,
    };
    bytes = binding.attach(&bytes).unwrap();
    let (tag, mut signed) = Reader::message(&bytes).unwrap();
    let mut writer = Writer::message(tag);
    writer
        .u32(signed.u32().unwrap() + fields.len() as u32)
        .unwrap();
    writer.bytes(signed.remaining()).unwrap();
    for (tag, field) in fields {
        writer.byte(*tag).unwrap();
        writer.len(field.len()).unwrap();
        writer.bytes(field).unwrap();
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
