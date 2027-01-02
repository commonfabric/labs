// Engine sessions with an authenticated D52 binding.
use commonfabric_core_identity::{session_anchor, sha256};
use commonfabric_core_protocol::interaction as wire;

async fn authenticate(
    s: &mut Socket,
    addr: SocketAddr,
    challenge: &[u8],
    slot: u16,
    signer: u8,
    live: bool,
    chain: &[Vec<u8>],
) -> wire::Session {
    let Control::Challenge {
        nonce, identity, ..
    } = Control::decode(challenge).unwrap()
    else {
        panic!("challenge")
    };
    let client_nonce = [11; 16];
    let socket::Detached { chain, keys, .. } = socket::detach(chain, None);
    let open = Control::Open(Open {
        kind: ClientKind::Engine(commonfabric_core_abi::session::CoreSupport {
            formats: vec![1],
            profiles: vec![commonfabric_core_verify::BOOTSTRAP_EXECUTION_PROFILE.0],
        }),
        understands: if live {
            vec![
                "base".into(),
                "parts".into(),
                "d52".into(),
                "live-edits".into(),
            ]
        } else {
            vec!["base".into(), "parts".into(), "d52".into()]
        },
        requires: vec!["d52-compact".into()],
        client_nonce,
        keys,
        signing_key: key(signer).public_key().to_vec(),
        signature: open_proof(&key(signer), &nonce, &identity, &addr.to_string()).unwrap(),
        chain,
        scope: None,
        client: None,
    });
    let reply = exchange(s, open.encode().unwrap()).await;
    assert!(
        matches!(Control::decode(&reply), Some(Control::Welcome { offers, .. })
        if offers.iter().any(|name| name == "d52-compact"))
    );
    let binding = wire::Session::decode(&reply).unwrap();
    assert_eq!(binding.session_slot, slot);
    assert_eq!(
        binding.session_anchor,
        session_anchor(&identity, &nonce, &client_nonce, key(signer).public_key())
    );
    binding
}
async fn signed_socket(server: &Server) -> (Socket, wire::Session) {
    signed_socket_as(server, 1).await
}

async fn signed_socket_as(server: &Server, signer: u8) -> (Socket, wire::Session) {
    socket_features(server, signer, true).await
}
async fn socket_features(server: &Server, signer: u8, live: bool) -> (Socket, wire::Session) {
    delegated_socket(server.addr, signer, live, &[]).await
}
async fn delegated_socket(
    addr: SocketAddr,
    signer: u8,
    live: bool,
    chain: &[Vec<u8>],
) -> (Socket, wire::Session) {
    let mut request = format!("ws://{addr}/ws").into_client_request().unwrap();
    request
        .headers_mut()
        .insert("sec-websocket-protocol", PROTOCOL.parse().unwrap());
    let (inner, _) = connect_async(request).await.unwrap();
    let mut s = Socket {
        inner,
        instance: [0; 32],
    };
    let challenge = receive(&mut s).await;
    let a = authenticate(&mut s, addr, &challenge, 0, signer, live, chain).await;
    (s, a)
}
