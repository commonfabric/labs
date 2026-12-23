//! A read-only guest can request an approved document or script. No guest
//! profiles, grants, uploads, presence or write authority cross this bridge.

use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use commonfabric_core_abi::Core;
use commonfabric_core_client::EngineMount;
use std::cell::RefCell;

pub(super) fn configuration() -> J {
    json!({"readOnly":true,"viewer":"guest","bounds":{
        "eventsPerSecond":1,"queuedEvents":1,"window":1,
        "presenceBytes":0,"presencePerSecond":1
    }})
}

pub(super) async fn asset(
    client: &Client,
    mount: &EngineMount,
    core: &RefCell<Core>,
    event: &J,
) -> Result<J> {
    let id = event["id"].as_u64().ok_or("Missing guest request")?;
    let refused = || json!({"kind":"result","id":id});
    let name = event["specifier"].as_str().ok_or("Missing guest file")?;
    let mut plan = [0; 32];
    if hex::decode_to_slice(event["plan"].as_str().unwrap_or_default(), &mut plan).is_err() {
        return Ok(refused());
    }
    let current = || core.borrow().native_guest_asset(mount.id(), plan, name);
    let Some(proof) = current() else {
        return Ok(refused());
    };
    let Ok(bytes) = client.guest_file(mount, &proof).await else {
        return Ok(refused());
    };
    if current().as_ref() != Some(&proof) {
        return Ok(refused());
    }
    Ok(json!({"kind":"result","id":id,"data":STANDARD.encode(bytes)}))
}
