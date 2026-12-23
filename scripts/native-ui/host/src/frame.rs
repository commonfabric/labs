//! Decode positional records and keep bindings on the host side of the UI boundary.
use commonfabric_core_client::{Entity, Result, parse_lenient, random};
use commonfabric_core_identity::sha256;
use serde_json::{Value as J, json};
use std::collections::HashMap;

pub enum Action {
    Select,
    Call(String, J),
    Gesture(String, J),
}

#[derive(Default)]
pub struct Frame {
    pub controls: HashMap<String, (u64, Action)>,
    mounted: bool,
    web: bool,
}

fn string<'a>(node: &'a J, key: &str) -> Result<&'a str> {
    node[key].as_str().ok_or_else(|| "Missing string".into())
}

fn number(n: &J) -> Result<u64> {
    let x = n.as_f64().ok_or("Expected number")?;
    if x.fract() != 0. || !(0.0..=9007199254740991.).contains(&x) {
        return Err("Invalid integer".into());
    }
    Ok(x as u64)
}

pub fn fill(args: &mut J, event: &J, viewer: &J) -> Result<()> {
    match args {
        J::Object(_) if *args == json!({"$viewer":true}) => *args = viewer.clone(),
        J::Object(_) if *args == json!({"$input":"number"}) => *args = event["value"].clone(),
        J::Object(_) if *args == json!({"$input":"string"}) => {
            let text = string(event, "text")?;
            if !(1..=500).contains(&text.chars().count()) {
                return Err("Invalid text".into());
            }
            *args = json!(text);
        }
        J::Object(m) => {
            for v in m.values_mut() {
                fill(v, event, viewer)?
            }
        }
        J::Array(a) => {
            for v in a {
                fill(v, event, viewer)?
            }
        }
        _ => {}
    }
    Ok(())
}

struct Context<'a> {
    pin: &'a J,
    receipt: &'a J,
    spec: Option<J>,
    current: bool,
    salt: &'a [u8; 32],
}

fn instance_id(text: &str) -> Result<String> {
    let address = parse_lenient(text, None)?;
    let Some(Entity::Row(id)) = address.entity() else {
        return Err("Expected an instance row".into());
    };
    if !address.tokens().is_empty() || address.to_canonical_string() != text {
        return Err("Expected a canonical instance address".into());
    }
    Ok(hex::encode(id))
}

impl Frame {
    pub fn decode(
        raw: &J,
        pin: &J,
        receipt: &J,
        salt: &[u8; 32],
        current: bool,
    ) -> Result<(J, Self)> {
        let mut frame = Self::default();
        let spec = if pin["template"].is_null() {
            None
        } else {
            Some(serde_json::from_str(string(pin, "template")?)?)
        };
        let ctx = Context {
            pin,
            receipt,
            spec,
            current,
            salt,
        };
        let root = frame.node(raw, &ctx, 0)?;
        if current && frame.mounted != ctx.spec.is_some() {
            return Err("Missing review".into());
        }
        Ok((root, frame))
    }

    fn node(&mut self, n: &J, ctx: &Context, depth: usize) -> Result<J> {
        if depth > 48 || n.as_object().map(|m| m.len()) != Some(8) {
            return Err("Invalid node".into());
        }
        let action = string(n, "0")?;
        let key = string(n, "2")?;
        let kind = string(n, "3")?;
        let size = number(&n["4"])?;
        let style = string(n, "5")?;
        let text = string(n, "6")?;
        let value = number(&n["7"])?;
        if ctx.current && kind == "trusted-slot" && depth == 1 && !self.mounted && n["1"] == false {
            self.mounted = true;
            return self.mount(serde_json::from_str(action)?, ctx);
        }
        if kind.starts_with("trusted-")
            || (!key.is_empty() && ctx.spec.as_ref().is_some_and(|s| s["key"] == key))
        {
            return Err("Reserved control".into());
        }
        if kind == "web-view" {
            if self.web
                || key != "original"
                || !action.is_empty()
                || n["1"] != false
                || !(100..=1200).contains(&size)
                || !matches!(
                    ctx.pin["slot"].as_str(),
                    Some("[UI.swiftUI]" | "[UI.android]")
                )
            {
                return Err("Invalid web view".into());
            }
            self.web = true;
            let source = string(&ctx.pin["grant"], "source")?;
            instance_id(source)?;
            let web = string(ctx.pin, "web")?;
            if web != format!("{source}/%5BUI%5D") {
                return Err("Unexpected web view source".into());
            }
            let mut leaf = json!({"kind":kind,"key":key,"text":text,"style":style,"size":size,"value":value,"action":"","children":[]});
            // Resolve only the application-approved provider. A pattern's
            // display text and keys never supply navigation destinations.
            if ctx.current {
                leaf["web"] = json!(web);
            }
            return Ok(leaf);
        }
        let mut children = Vec::new();
        if n["1"] != false {
            let slots = n["1"].as_object().ok_or("Invalid slots")?;
            for i in 0..slots.len() {
                let slot = slots.get(&i.to_string()).ok_or("Missing slot")?;
                if !ctx.current && depth == 0 && slot["3"] == "trusted-slot" {
                    continue;
                }
                if let Some(list) = slot.as_array() {
                    for child in list {
                        children.push(self.node(child, ctx, depth + 1)?)
                    }
                } else {
                    children.push(self.node(slot, ctx, depth + 1)?)
                }
            }
        }
        let mut token = String::new();
        if ctx.current && !action.is_empty() {
            let binding = if action == "select" {
                Action::Select
            } else {
                let data: J = serde_json::from_str(action)?;
                let verb = string(&data, "verb")?;
                let address = string(&ctx.pin["verbs"], verb)?;
                if ctx.spec.as_ref().is_some_and(|s| {
                    s["verb"] == verb
                        || ctx.pin["verbs"][s["verb"].as_str().unwrap_or("")] == address
                }) {
                    return Err("Review required".into());
                }
                Action::Call(address.to_owned(), data["args"].clone())
            };
            // Preserve the identity of a text field while unrelated rows change.
            token = hex::encode(sha256(
                &[ctx.salt.as_slice(), &value.to_le_bytes(), action.as_bytes()].concat(),
            ));
            self.controls.insert(token.clone(), (value, binding));
        }
        Ok(
            json!({ "kind":kind,"key":key,"text":text,"style":style,"size":size,"value":value,"action":token,"children":children }),
        )
    }

    fn mount(&mut self, mut review: J, ctx: &Context) -> Result<J> {
        let spec = ctx.spec.as_ref().ok_or("Unexpected review")?;
        let pin = ctx.pin;
        let shown = &review["shown"];
        let grant = &pin["grant"];
        let level = string(shown, "level")?;
        let x: f64 = level.parse()?;
        if !x.is_finite()
            || x < spec["minimum"].as_f64().ok_or("Minimum")?
            || x > spec["maximum"].as_f64().ok_or("Maximum")?
            || level.len() > 24
            || !level.bytes().all(|b| b.is_ascii_digit() || b == b'.')
            || review["manifest"] != pin["template"]
            || shown["template"] != hex::encode(sha256(string(&review, "manifest")?.as_bytes()))
            || spec["slot"] != pin["slot"]
            || shown["slot"] != pin["slot"]
            || string(shown, "view")? != string(&pin["review"], "view")?
            || string(shown, "verb")? != string(&pin["review"], "verb")?
            || !commonfabric_core_client::matches_reviewed_ui(spec, shown)
            || hex::decode(string(shown, "contract")?)
                .map_err(|_| "Invalid contract")?
                .len()
                != 32
            || hex::decode(string(shown, "owner")?)
                .map_err(|_| "Invalid owner")?
                .len()
                != 32
            || shown["wrapper"] != grant["plan"]
            || shown["plan"] != grant["providerPlan"]
            || string(shown, "provider")? != instance_id(string(grant, "source")?)?
            || string(shown, "presenter")? != instance_id(string(grant, "address")?)?
        {
            return Err("Unapproved review".into());
        }
        let locked = review["locked"].as_bool().ok_or("Missing lock state")?;
        let detail =
            string(spec, if locked { "completed" } else { "text" })?.replace("{level}", level);
        let mut token = String::new();
        // The server resolves the write policy. Only this host can add a
        // badge after matching the delivery to the installed view and verb.
        if ctx.receipt.get("user_position") != Some(&J::Null)
            || !["render_seq", "position", "sub_id"]
                .iter()
                .all(|k| ctx.receipt[k].is_u64())
        {
            return Err("Invalid delivery evidence".into());
        }
        if !locked {
            for key in ["render_seq", "position", "user_position", "sub_id"] {
                review[key] = ctx.receipt[key].clone();
            }
            token = hex::encode(random::<32>()?);
            let address = string(&pin["verbs"], string(spec, "verb")?)?;
            self.controls.insert(
                token.clone(),
                (0, Action::Gesture(address.to_owned(), review)),
            );
        }
        Ok(
            json!({"kind":format!("trusted-{}",string(spec,"kind")?),"key":spec["key"],
          "reviewBadge":"Fabric · binding verified",
          "reviewSurface":spec["surface"],"reviewAction":spec["action"],
          "style":format!("{} · {detail}",string(spec,"title")?),"size":4,"value":0,"action":token,
          "text":if locked{""}else{string(spec,"label")?},"children":[]}),
        )
    }
}
