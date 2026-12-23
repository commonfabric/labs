//! The reference service. Each call has one outcome for the lifetime of
//! the process. A person decides pending orders on standard input.

use std::{
    collections::BTreeMap,
    fs, io,
    os::unix::fs::PermissionsExt,
    sync::{Arc, Condvar, Mutex},
    time::Duration,
};

use harness_kit::{
    http::{Address, Bind, Body, Reply, Request, Response, Server},
    temp::TempDir,
};
use harness_records::{
    CallId, CallRequest, Class, DescribedTool, Digest, Disposition, ENDPOINT_SECRET_HEADER,
    ENDPOINT_SECRET_SCHEME, EndpointError, Health, Label, ModelView, PendingOn, ReferencePosition,
    Referent, Resource, RunsIn, Span, ToolDescriptor, ToolEffect, ToolList, ToolOutcome,
};
use serde_json::json;

use crate::Result;

fn tools() -> ToolList {
    let tools = [
        ("list_flavors", "List today's flavors", ToolEffect::Read, None),
        ("place_order", "Save an order receipt", ToolEffect::Change, None),
        ("confirm_order", "Ask a person to confirm the order", ToolEffect::Change, None),
        ("show_sample", "Show a color sample", ToolEffect::Read, None),
        ("find_order", "Find the open order", ToolEffect::Read, None),
        ("read_order", "Read an order", ToolEffect::Read, Some("order")),
        ("read_recipe", "Read a recipe", ToolEffect::Read, Some("recipe")),
    ].into_iter().map(|(name, title, effect, kind)| DescribedTool {
        sink: None,
        label: Some(Label::default()),
        descriptor: ToolDescriptor {
            name: harness_records::ToolName::new(name).expect("valid tool name"),
            title: title.into(),
            description: format!("{title}."),
            input_schema: if kind.is_some() {
                json!({"type":"object","properties":{"item":{"type":"string"}},"required":["item"],"additionalProperties":false})
            } else {
                json!({"type":"object","additionalProperties":false})
            },
            effect,
            references: kind.map(|kind| ReferencePosition { pointer: "/item".into(), kind: Some(kind.into()) }).into_iter().collect(),
            concurrent: effect == ToolEffect::Read,
            repeatable_for_ms: None,
            runs_in: RunsIn::Service,
            owes: vec![],
            view_bytes: Some(4096),
        },
    }).collect();
    ToolList { tools }
}

fn outcome(disposition: Disposition) -> ToolOutcome {
    ToolOutcome {
        label: Some(Label::default()),
        ..ToolOutcome::of(disposition)
    }
}

fn ok(text: &str) -> ToolOutcome {
    ToolOutcome {
        view: Some(ModelView {
            text: vec![Span::Text(text.into())],
            ..Default::default()
        }),
        ..outcome(Disposition::Ok)
    }
}

fn refused(class: &str) -> ToolOutcome {
    outcome(Disposition::Refused {
        class: Class::new(class).expect("valid class"),
    })
}

/// The picture `show_sample` attaches, served as it is.
const SAMPLE: &[u8] = include_bytes!("../sample.png");

fn error(status: u16, class: Class, message: &str) -> Response {
    Response::json(
        status,
        &json!(EndpointError {
            class,
            message: message.into()
        }),
    )
}

#[derive(Default)]
struct Calls {
    outcomes: Mutex<BTreeMap<CallId, ToolOutcome>>,
    changed: Condvar,
}

impl Calls {
    fn decide(&self, id: &CallId, decision: ToolOutcome) -> bool {
        let mut held = self.outcomes.lock().unwrap();
        if let Some(current) = held.get_mut(id)
            && matches!(current.disposition, Disposition::Pending { .. })
        {
            *current = decision;
            self.changed.notify_all();
            return true;
        }
        false
    }

    fn get(&self, id: CallId) -> Response {
        let (held, _) = self
            .changed
            .wait_timeout_while(
                self.outcomes.lock().unwrap(),
                Duration::from_secs(20),
                |calls| {
                    calls
                        .get(&id)
                        .is_some_and(|call| matches!(call.disposition, Disposition::Pending { .. }))
                },
            )
            .unwrap();
        match held.get(&id) {
            Some(outcome) => Response::json(200, &json!(outcome)),
            None => error(404, Class::invalid(), "Unknown call."),
        }
    }
}

struct Service {
    calls: Arc<Calls>,
    receipts: TempDir,
    authorization: String,
}

impl Service {
    fn invoke(&self, call: &CallRequest) -> io::Result<ToolOutcome> {
        let input = &call.input;
        if !call.values.is_empty() {
            return Ok(refused("input"));
        }
        if call.tool.as_str() == "read_order" && *input == json!({"item":"of:order-1"}) {
            return Ok(ok("Two loaves."));
        }
        if call.tool.as_str() == "read_recipe" && *input == json!({"item":"of:recipe-1"}) {
            return Ok(ok("Mix flour, water and salt."));
        }
        if *input != json!({}) {
            return Ok(refused("input"));
        }
        Ok(match call.tool.as_str() {
            "list_flavors" => ok("rye, spelt"),
            "place_order" => {
                let file = self
                    .receipts
                    .path()
                    .join(Digest::of(call.context.call.as_str().as_bytes()).as_str());
                fs::write(&file, b"Two loaves.\n")?;
                let mut placed = ok("Order placed.");
                placed.resources.push(Resource {
                    kind: "receipt".into(),
                    locator: file.display().to_string(),
                    retention: "Until the service stops.".into(),
                    removal: "Remove the receipt file.".into(),
                });
                placed
            }
            "confirm_order" => {
                println!("pending {}", call.context.call);
                outcome(Disposition::Pending {
                    on: PendingOn::Person,
                })
            }
            "show_sample" => ToolOutcome {
                label: Some(Label::default()),
                ..serde_json::from_str(include_str!(
                    "../../records/examples/ToolOutcome.attachment.json"
                ))?
            },
            "find_order" => ToolOutcome {
                view: Some(ModelView {
                    text: vec![
                        Span::Text("order ".into()),
                        Span::Referent(0),
                        Span::Text(" found".into()),
                    ],
                    ..Default::default()
                }),
                referents: vec![Referent {
                    identity: "of:order-1".into(),
                    space: Some("did:key:z6MkShop".into()),
                    kind: "order".into(),
                    shape: "An order of two loaves.".into(),
                    label: Some(Label::default()),
                }],
                ..outcome(Disposition::Ok)
            },
            _ => refused("invalid"),
        })
    }

    fn post(&self, body: &[u8]) -> Response {
        let Ok(call) = serde_json::from_slice::<CallRequest>(body) else {
            return error(400, Class::invalid(), "Invalid call request.");
        };
        let id = &call.context.call;
        if id.as_str().is_empty()
            || !id
                .as_str()
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.:~".contains(&b))
        {
            return error(400, Class::invalid(), "Invalid call identifier.");
        }
        let mut held = self.calls.outcomes.lock().unwrap();
        if let Some(previous) = held.get(id) {
            return Response::json(200, &json!(previous));
        }
        match self.invoke(&call) {
            Ok(result) => {
                let response = Response::json(200, &json!(result));
                held.insert(id.clone(), result);
                response
            }
            Err(_) => error(500, Class::fault(), "Could not complete the call."),
        }
    }

    /// The bytes of an attachment a call's outcome names, at
    /// `/calls/{call}/attachments/{digest}`.
    fn attachment(&self, path: &str) -> Response {
        let Some((id, digest)) = path["/calls/".len()..].split_once("/attachments/") else {
            return error(404, Class::unsupported(), "Unknown request.");
        };
        let held = self.calls.outcomes.lock().unwrap();
        let named = held.get(&CallId::from(id)).is_some_and(|outcome| {
            outcome.view.as_ref().is_some_and(|view| {
                view.attachments
                    .iter()
                    .any(|attachment| attachment.digest.as_str() == digest)
            })
        });
        if !named || Digest::of(SAMPLE).as_str() != digest {
            return error(404, Class::not_found(), "No such attachment.");
        }
        Response {
            status: 200,
            headers: vec![("content-type".into(), "image/png".into())],
            body: Body::Whole(SAMPLE.to_vec()),
        }
    }

    fn handle(&self, request: Request) -> Response {
        let mut auth = request
            .headers
            .iter()
            .filter(|(name, _)| name.eq_ignore_ascii_case(ENDPOINT_SECRET_HEADER));
        if auth
            .next()
            .is_none_or(|(_, value)| value != &self.authorization)
            || auth.next().is_some()
        {
            return error(401, Class::authority(), "Authorization required.");
        }
        match (request.method.as_str(), request.path()) {
            ("GET", "/tools") => Response::json(200, &json!(tools())),
            ("GET", "/health") => Response::json(
                200,
                &json!(Health {
                    reachable: true,
                    detail: None
                }),
            ),
            ("POST", "/calls") => self.post(&request.body),
            ("GET", path) if path.starts_with("/calls/") && path.contains("/attachments/") => {
                self.attachment(path)
            }
            (method, path) if path.starts_with("/calls/") && path.len() > 7 => {
                let id = CallId::from(&path[7..]);
                match method {
                    "GET" => self.calls.get(id),
                    "DELETE" => {
                        self.calls.decide(&id, refused("cancelled"));
                        Response::empty(204)
                    }
                    _ => error(400, Class::unsupported(), "Unsupported method."),
                }
            }
            _ => error(404, Class::unsupported(), "Unknown request."),
        }
    }
}

pub fn serve(address: Address, secret: String) -> Result<()> {
    let calls = Arc::new(Calls::default());
    let service = Service {
        calls: calls.clone(),
        receipts: TempDir::new("receipts")?,
        authorization: format!("{ENDPOINT_SECRET_SCHEME} {secret}"),
    };
    let bind = match address {
        Address::Unix(path) => Bind::Unix(path),
        Address::Loopback(address) => Bind::Tcp(address),
    };
    let server = Server::start(
        bind,
        Arc::new(move |request| Reply::Respond(service.handle(request))),
    )?;
    match server.address() {
        Address::Unix(path) => {
            fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
            println!("{}", path.display());
        }
        Address::Loopback(address) => println!("http://{address}"),
    }
    for line in io::stdin().lines() {
        let line = line?;
        if line == "quit" {
            return Ok(());
        }
        if let Some((decision, id)) = line.split_once(' ') {
            let result = match decision {
                "approve" => ok("confirmed"),
                "decline" => refused("declined"),
                _ => continue,
            };
            if !calls.decide(&id.into(), result) {
                eprintln!("No such pending order.");
            }
        }
    }
    // A service started without an input stream can still serve calls.
    loop {
        std::thread::park();
    }
}
