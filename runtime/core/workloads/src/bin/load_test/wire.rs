//! One signed Row socket per actor, with a durable receipt for each edit.
use super::fixture::{Fixture, Room};
use commonfabric_core_client::{ClientConfig, Id, Result, now, random};
use commonfabric_core_identity::SigningKey;
use commonfabric_core_protocol::{
    argument::{Argument, encode_arguments},
    lifecycle::{PROTOCOL, open_proof, verify_welcome},
    protocol::{ClientMessage, EventMessage, ServerMessage, SubscribeMessage, ViewWindow},
    session::{ClientKind, Control, Open},
};
use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpStream;
use tokio_tungstenite::{
    Connector, MaybeTlsStream, WebSocketStream, connect_async_tls_with_config,
    tungstenite::{Message, client::IntoClientRequest},
};

pub type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

pub async fn receive(s: &mut Socket) -> Result<Message> {
    let message = s.next().await.ok_or("Disconnected")??;
    if message.is_close() {
        return Err("Disconnected".into());
    }
    Ok(message)
}

pub async fn login(url: &str, key: SigningKey) -> Result<Socket> {
    let mut request = url.into_client_request()?;
    let authority = request
        .uri()
        .authority()
        .ok_or("Expected authority")?
        .to_string();
    request
        .headers_mut()
        .insert("sec-websocket-protocol", PROTOCOL.parse()?);
    let tls = Connector::Rustls(ClientConfig::default().tls()?);
    let (mut s, _) = connect_async_tls_with_config(request, None, true, Some(tls)).await?;
    let Some(Control::Challenge {
        nonce, identity, ..
    }) = Control::decode(&receive(&mut s).await?.into_data())
    else {
        return Err("Expected challenge".into());
    };
    let client_nonce = random()?;
    let open = Control::Open(Open {
        kind: ClientKind::Row,
        understands: vec!["base".into()],
        requires: vec![],
        client_nonce,
        keys: vec![],
        signing_key: key.public_key().to_vec(),
        signature: open_proof(&key, &nonce, &identity, &authority)?,
        chain: vec![],
        scope: None,
        client: None,
    });
    s.send(Message::binary(open.encode().ok_or("Invalid open")?))
        .await?;
    let Some(Control::Welcome {
        principal,
        server_key,
        server_signature,
        ..
    }) = Control::decode(&receive(&mut s).await?.into_data())
    else {
        return Err("Login refused".into());
    };
    verify_welcome(
        &identity,
        &client_nonce,
        &principal,
        server_key.as_deref().unwrap(),
        &server_signature,
    )?;
    if principal != key.did().as_str() {
        return Err("Wrong principal".into());
    }
    Ok(s)
}

pub async fn subscribe(s: &mut Socket, room: Room, view: u32) -> Result<()> {
    let request = ClientMessage::Subscribe(SubscribeMessage {
        sub_id: 1,
        request_id: 1,
        space: room.space.to_vec(),
        instance: room.instance.to_vec(),
        view,
        parameters: vec![],
        window: ViewWindow {
            cursor: vec![],
            count: 10,
        },
        held_plan_hashes: vec![],
        positions: None,
        include_changes: false,
        session_values: vec![],
    });
    s.send(Message::binary(request.encode()?)).await?;
    match ServerMessage::decode_positioned(&receive(s).await?.into_data())?.0 {
        ServerMessage::First(m) if m.sub_id == 1 && m.request_id == 1 && !m.rows.is_empty() => {
            Ok(())
        }
        ServerMessage::Refusal(r) => Err(format!("Subscription refused {:?}", r.reason).into()),
        _ => Err("Expected initial window".into()),
    }
}

pub fn edit(f: &Fixture, room: Room, id: Id, text: &str) -> Result<Message> {
    let mut fields = std::collections::BTreeMap::new();
    if let Some(field) = f.text_field {
        fields.insert(field, Argument::Text(text.into()));
    }
    let arguments = encode_arguments(&fields).ok_or("Invalid arguments")?;
    let event = EventMessage {
        space: room.space.to_vec(),
        instance: room.instance.to_vec(),
        plan: Some(f.plan),
        handler: f.verb,
        client_event_id: id.to_vec(),
        created_at_ms: now() as f64,
        arguments,
        session_values: vec![],
        dependencies: vec![],
        evidence: None,
        owning_row: None,
        statement: vec![],
    };
    Ok(Message::binary(ClientMessage::Event(event).encode()?))
}
