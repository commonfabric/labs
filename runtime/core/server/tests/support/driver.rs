//! A signed loopback row client. Each operation retains intervening deliveries
//! and checks the shared session sequence, including source replies.

// Integration crates share this module and use different subsets of its API.
#![allow(dead_code)]

use std::{
    net::SocketAddr,
    time::{SystemTime, UNIX_EPOCH},
};

use commonfabric_core_abi::source::{LockMode, SourceBundle, SourceMessage};
use commonfabric_core_identity::SigningKey;
use commonfabric_core_server::{
    auth::PROTOCOL,
    lifecycle::{open_proof, verify_welcome},
    protocol::{
        ClientMessage, DecodeError, EventMessage, Outcome, Positions, ServerMessage,
        SubscribeMessage, UnsubscribeMessage, ViewWindow, WindowMessage,
    },
};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use tokio::net::TcpStream;
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Bootstrap {
    space_id: String,
    instances: Vec<Instance>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Instance {
    instance_id: String,
    plan_hash: String,
    root_view_id: u32,
}

#[derive(Debug)]
pub struct Root {
    pub instance_id: [u8; 32],
    pub plan_hash: [u8; 32],
    pub root_view_id: u32,
}

#[derive(Debug)]
pub enum Delivery {
    View(ServerMessage),
    Source(SourceMessage),
}

impl Delivery {
    fn sequence(&self) -> u64 {
        match self {
            Self::View(ServerMessage::First(m)) => m.seq,
            Self::View(ServerMessage::Frame(m)) => m.seq,
            Self::View(ServerMessage::Refusal(m)) => m.seq,
            Self::View(ServerMessage::Stream(m)) => m.seq,
            Self::Source(
                SourceMessage::SavePatternResult { seq, .. }
                | SourceMessage::SourceReply { seq, .. },
            ) => *seq,
            Self::Source(_) => panic!("Expected a server reply"),
        }
    }
}

pub struct RowDriver {
    socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
    space: Vec<u8>,
    pub root: Root,
    pub generation: Option<u64>,
    messages: Vec<Delivery>,
    request: u32,
}

impl RowDriver {
    /// The prefix is empty for a single space or the space's route in a pool.
    pub async fn connect(
        addr: SocketAddr,
        prefix: &str,
        key: &SigningKey,
        server: &str,
        plan: Option<[u8; 32]>,
    ) -> Self {
        let mut request = format!("ws://{addr}/ws").into_client_request().unwrap();
        request
            .headers_mut()
            .insert("sec-websocket-protocol", PROTOCOL.parse().unwrap());
        let (mut socket, _) = connect_async(request).await.unwrap();
        use commonfabric_core_abi::session::{ClientKind, Control, Open};
        let Control::Challenge {
            identity, nonce, ..
        } = Control::decode(&socket.next().await.unwrap().unwrap().into_data()).unwrap()
        else {
            panic!("Missing challenge")
        };
        assert_eq!(server, identity);
        let mut client_nonce = [0; 16];
        getrandom::fill(&mut client_nonce).unwrap();
        let message = Control::Open(Open {
            kind: ClientKind::Row,
            understands: vec!["base".into()],
            requires: vec!["base".into()],
            client_nonce,
            keys: vec![],
            signing_key: key.public_key().to_vec(),
            signature: open_proof(key, &nonce, server, &addr.to_string()).unwrap(),
            chain: vec![],
            scope: None,
            client: None,
        });
        socket
            .send(Message::Binary(message.encode().unwrap().into()))
            .await
            .unwrap();
        let Control::Welcome {
            principal,
            server_key,
            server_signature,
            token,
            ..
        } = Control::decode(&socket.next().await.unwrap().unwrap().into_data()).unwrap()
        else {
            panic!("Missing welcome")
        };
        assert_eq!(principal, key.did().as_str());
        verify_welcome(
            server,
            &client_nonce,
            &principal,
            server_key.as_deref().unwrap(),
            &server_signature,
        )
        .unwrap();
        let (status, body) = super::socket::get_with_bearer(
            addr,
            &format!("{prefix}/api/bootstrap"),
            Some(&hex::encode(token)),
        )
        .await;
        assert_eq!(status, 200);
        let metadata: Bootstrap = serde_json::from_slice(&body).unwrap();
        let instance = metadata
            .instances
            .into_iter()
            .find(|row| plan.is_none_or(|hash| row.plan_hash == hex::encode(hash)))
            .expect("Missing bootstrap root");
        let root = Root {
            instance_id: hex::decode(instance.instance_id)
                .unwrap()
                .try_into()
                .unwrap(),
            plan_hash: hex::decode(instance.plan_hash).unwrap().try_into().unwrap(),
            root_view_id: instance.root_view_id,
        };
        Self {
            socket,
            space: hex::decode(metadata.space_id).unwrap(),
            root,
            messages: vec![],
            generation: None,
            request: 0,
        }
    }

    async fn send(&mut self, bytes: Vec<u8>) {
        self.socket
            .send(Message::Binary(bytes.into()))
            .await
            .unwrap();
    }

    /// All deliveries observed so far, including unrelated frames and streams.
    pub fn messages(&self) -> &[Delivery] {
        &self.messages
    }

    /// Reads the next known delivery, including unsolicited pushes.
    pub async fn receive(&mut self) -> &Delivery {
        loop {
            let packet = self
                .socket
                .next()
                .await
                .expect("Row session closed")
                .unwrap();
            let bytes = match packet {
                Message::Binary(bytes) => bytes,
                Message::Ping(_) | Message::Pong(_) => continue,
                other => panic!("Expected a binary reply, got {other:?}"),
            };
            let message = match bytes.get(5) {
                Some(10 | 11) => Delivery::Source(SourceMessage::decode(&bytes).unwrap()),
                _ => match ServerMessage::decode_positioned(&bytes) {
                    Ok((view, generation)) => {
                        if generation.is_some() {
                            self.generation = generation;
                        }
                        Delivery::View(view)
                    }
                    Err(DecodeError::Unknown { .. }) => continue,
                    Err(error) => panic!("{error}"),
                },
            };
            assert_eq!(message.sequence(), self.messages.len() as u64 + 1);
            self.messages.push(message);
            return self.messages.last().unwrap();
        }
    }

    async fn exchange<T>(&mut self, bytes: Vec<u8>, select: impl Fn(&Delivery) -> Option<T>) -> T {
        self.send(bytes).await;
        loop {
            if let Some(reply) = select(self.receive().await) {
                return reply;
            }
        }
    }

    async fn view(&mut self, message: ClientMessage, sub_id: u32) -> ServerMessage {
        let request = self.request;
        let mut bytes = message.encode().unwrap();
        if matches!(
            message,
            ClientMessage::Subscribe(SubscribeMessage {
                positions: Some(_),
                ..
            })
        ) {
            bytes = commonfabric_core_server::protocol::with_generation(
                bytes,
                self.generation.expect("Missing resume generation"),
            )
            .unwrap();
        }
        self.exchange(bytes, |delivery| {
            let Delivery::View(view) = delivery else {
                return None;
            };
            let matched = match view {
                ServerMessage::First(m) => m.sub_id == sub_id && m.request_id == request,
                ServerMessage::Refusal(m) => m.sub_id == sub_id && m.request_id == request,
                ServerMessage::Frame(m) => m
                    .deltas
                    .iter()
                    .any(|d| d.sub_id == sub_id && d.request_id == Some(request)),
                ServerMessage::Stream(_) => false,
            };
            matched.then(|| view.clone())
        })
        .await
    }

    pub async fn subscribe(
        &mut self,
        sub_id: u32,
        held: Option<(u64, Positions)>,
    ) -> ServerMessage {
        if let Some((generation, _)) = held {
            self.generation = Some(generation);
        }
        let positions = held.map(|(_, positions)| positions);
        self.request += 1;
        let message = SubscribeMessage {
            sub_id,
            request_id: self.request,
            space: self.space.clone(),
            instance: self.root.instance_id.to_vec(),
            view: self.root.root_view_id,
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 50,
            },
            held_plan_hashes: positions
                .map(|_| vec![self.root.plan_hash])
                .unwrap_or_default(),
            positions,
            include_changes: false,
            session_values: vec![],
        };
        self.view(ClientMessage::Subscribe(message), sub_id).await
    }

    pub async fn window(&mut self, sub_id: u32, window: ViewWindow) -> ServerMessage {
        self.request += 1;
        self.view(
            ClientMessage::Window(WindowMessage {
                sub_id,
                request_id: self.request,
                window,
            }),
            sub_id,
        )
        .await
    }

    pub async fn unsubscribe(&mut self, sub_id: u32) {
        self.send(
            ClientMessage::Unsubscribe(UnsubscribeMessage { sub_id })
                .encode()
                .unwrap(),
        )
        .await;
    }

    /// Retain the returned message for a retry on another connection.
    pub fn event(&self, handler: u32, arguments: Vec<u8>, id: Option<Vec<u8>>) -> EventMessage {
        EventMessage {
            client_event_id: id.unwrap_or_else(|| {
                let mut id = vec![0; 16];
                getrandom::fill(&mut id).unwrap();
                id
            }),
            space: self.space.clone(),
            instance: self.root.instance_id.to_vec(),
            plan: Some(self.root.plan_hash),
            handler,
            created_at_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_millis() as f64,
            owning_row: None,
            arguments,
            session_values: vec![],
            dependencies: vec![],
            evidence: None,
            statement: vec![],
        }
    }

    /// Returns the complete receipt or admission response for this event.
    pub async fn invoke(&mut self, event: &EventMessage) -> Outcome {
        self.exchange(
            ClientMessage::Event(event.clone()).encode().unwrap(),
            |delivery| {
                let Delivery::View(ServerMessage::Frame(frame)) = delivery else {
                    return None;
                };
                frame
                    .replies
                    .iter()
                    .find(|item| item.client_event_id == event.client_event_id)
                    .map(|item| item.kind.clone())
            },
        )
        .await
    }

    pub async fn save(
        &mut self,
        bundle: SourceBundle,
        lock_mode: LockMode,
        expected_plan_hash: Option<[u8; 32]>,
    ) -> SourceMessage {
        self.request += 1;
        let request = self.request;
        let message = SourceMessage::SavePattern {
            request_id: request,
            space: self.space.clone(),
            bundle,
            lock_mode,
            expected_plan_hash,
        };
        use commonfabric_core_abi::administration::{Condition, Options};
        let bytes = message
            .encode_with(&Options {
                condition: Some(Condition::First),
                ..Default::default()
            })
            .unwrap();
        self.exchange(bytes, |delivery| match delivery {
            Delivery::Source(reply @ SourceMessage::SavePatternResult { request_id, .. })
                if *request_id == request =>
            {
                Some(reply.clone())
            }
            _ => None,
        })
        .await
    }

    pub async fn source(&mut self, plan_hash: [u8; 32]) -> SourceMessage {
        self.request += 1;
        let request = self.request;
        let message = SourceMessage::FetchSource {
            request_id: request,
            space: self.space.clone(),
            plan_hash,
        };
        self.exchange(message.encode().unwrap(), |delivery| match delivery {
            Delivery::Source(reply @ SourceMessage::SourceReply { request_id, .. })
                if *request_id == request =>
            {
                Some(reply.clone())
            }
            _ => None,
        })
        .await
    }

    pub async fn close(mut self) {
        self.socket.close(None).await.unwrap();
    }
}
