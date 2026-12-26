//! Presses a reviewed action of a pattern from outside its template.
//!
//!     press <endpoint> <deployment> <key file> <journal> <verb address> <action> <args> <session>

use std::sync::Arc;

use commonfabric_core_client::{Client, ClientConfig, Credentials, Journal, parse_lenient};
use commonfabric_core_identity::SigningKey;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let arguments: Vec<String> = std::env::args().collect();
    let [
        _,
        endpoint,
        deployment,
        key,
        journal,
        address,
        action,
        args,
        session,
    ] = &arguments[..]
    else {
        return Err("press <endpoint> <deployment> <key file> <journal> <verb address> <action> <args> <session>".into());
    };
    let seed = <[u8; 32]>::try_from(std::fs::read(key)?).map_err(|_| "Expected a 32-byte seed")?;
    let credentials = Credentials {
        signer: SigningKey::from_seed(&seed),
        chain: vec![],
        scope: None,
        deployment: Some(deployment.parse()?),
    };
    let config = ClientConfig {
        engine: true,
        ..Default::default()
    };
    let mut client = Client::connect_with_config(
        endpoint,
        Arc::new(credentials),
        Journal(journal.into()),
        None,
        config,
    )
    .await?;
    let mut id = [0; 32];
    getrandom::fill(&mut id)?;
    let outcome = client
        .press(
            &parse_lenient(address, None)?,
            action,
            serde_json::from_str(args)?,
            &serde_json::from_str(session)?,
            id,
        )
        .await?;
    println!("{}", outcome.json);
    Ok(())
}
