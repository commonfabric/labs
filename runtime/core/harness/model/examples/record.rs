//! Records one exchange with a model service as a file the T-HTEST-6 test
//! replays.
//!
//! This program sends a request to the gateway its configuration names and
//! is billed for it. No test runs it. A person runs it by hand:
//!
//! ```text
//! cargo run -p harness-model --example record -- \
//!     --configuration gateways.json \
//!     --credentials ~/.config/harness/credentials.json \
//!     --request recordings/responses/message.json \
//!     --source "the deployment's gateway, 2026-12-15" \
//!     --out recordings/responses/message.json
//! ```
//!
//! `--request` names a recording, of which the `about`, `format`, and
//! `request` members are read. Any constructed recording can be given, to
//! replace it with one a service returned. The request's `model.gateway`
//! names the entry of the configuration to send it to. `--owner` names
//! the owner of the credential where the entry does not.
//!
//! The file written holds no credential: the request's body, and the
//! response with its identifiers and times left out. Read it before
//! committing it, because it holds whatever the model wrote.

#[cfg(not(target_arch = "wasm32"))]
mod record {
    use std::{
        collections::BTreeMap,
        num::NonZeroU32,
        sync::{Arc, Mutex},
    };

    use harness_loop::{Attachments, Canceled, Fault, Gateways, ModelRequest, Parts, Purpose};
    use harness_model::{
        Configuration, CredentialFile, Exchange, Format, ModelGateways, ProcessEnvironment, Tap,
        recording::{Expected, Origin, RecordedResponse, Recording},
    };
    use harness_records::{AttemptId, Boundary, Class, Digest, RunId, SessionId};
    use serde_json::Value;

    #[derive(Default)]
    struct Kept(Mutex<Vec<Exchange>>);

    impl Tap for Kept {
        fn exchange(&self, exchange: &Exchange) {
            self.0.lock().unwrap().push(exchange.clone());
        }
    }

    #[derive(Default)]
    struct Heard(Mutex<Vec<String>>);

    impl Parts for Heard {
        fn text(&self, text: &str) {
            self.0.lock().unwrap().push(text.to_owned());
        }
    }

    /// A recorded request refers to no file.
    struct NoFiles;

    impl Attachments for NoFiles {
        fn read(&self, _: &Digest) -> Result<Vec<u8>, Fault> {
            Err(Fault {
                boundary: Boundary::Store,
                class: Class::not_found(),
                message: "A recorded request has no attachments.".into(),
                detail: None,
            })
        }
    }

    fn arguments() -> Result<BTreeMap<String, String>, String> {
        let mut read = BTreeMap::new();
        let mut arguments = std::env::args().skip(1);
        while let Some(name) = arguments.next() {
            let Some(name) = name.strip_prefix("--") else {
                return Err(format!("`{name}` is not an option"));
            };
            let value = arguments
                .next()
                .ok_or_else(|| format!("`--{name}` has no value"))?;
            read.insert(name.to_owned(), value);
        }
        Ok(read)
    }

    fn read_json<T: serde::de::DeserializeOwned>(path: &str) -> Result<T, String> {
        let text = std::fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
        serde_json::from_str(&text).map_err(|error| format!("{path}: {error}"))
    }

    pub async fn run() -> Result<(), String> {
        let arguments = arguments()?;
        let argument = |name: &str| {
            arguments
                .get(name)
                .ok_or_else(|| format!("`--{name}` is not given"))
        };
        let configuration: Configuration = read_json(argument("configuration")?)?;
        let mut recording: Recording = read_json(argument("request")?)?;
        let kept = Arc::new(Kept::default());
        let gateways = ModelGateways::new(
            &configuration,
            CredentialFile::new(argument("credentials")?),
            Arc::new(ProcessEnvironment),
        )
        .map_err(|fault| fault.message)?
        .with_tap(kept.clone());
        let request = &recording.request;
        let gateway = gateways
            .gateway(&request.model, arguments.get("owner").map(String::as_str))
            .map_err(|fault| fault.message)?;
        let support = gateway.support();
        if support.format != recording.format {
            return Err(format!(
                "the recording is of the format `{}` and the gateway `{}` speaks `{}`",
                recording.format.name(),
                request.model.gateway,
                support.format.name()
            ));
        }

        let (session, run) = (
            SessionId::from(request.session.as_str()),
            RunId::from("run-1"),
        );
        let attempt = AttemptId::from("run-1-s1-a1");
        let (tools, context) = (request.tools()?, request.context());
        let (canceled, heard) = (Canceled::new(), Heard::default());
        let result = gateway
            .send(
                ModelRequest {
                    session: &session,
                    run: &run,
                    attempt: &attempt,
                    number: NonZeroU32::MIN,
                    purpose: if request.summary {
                        Purpose::Summary
                    } else {
                        Purpose::Step
                    },
                    model: &request.model,
                    instructions: request.instructions.as_deref(),
                    tools: &tools,
                    context: &context,
                    attribution: &request.attribution,
                    attachments: &NoFiles,
                    canceled: &canceled,
                },
                &heard,
            )
            .await;

        let exchanges = kept.0.lock().unwrap();
        let Some(exchange) = exchanges.last() else {
            return Err(match result {
                Err(failure) => format!("no request was sent: {}", failure.message),
                Ok(_) => "no request was sent".into(),
            });
        };
        recording.origin = Origin::Recorded;
        recording.source = argument("source")?.clone();
        recording.path.clone_from(&exchange.path);
        recording.sent = serde_json::from_slice(&exchange.request_body).unwrap_or(Value::Null);
        recording.response = RecordedResponse::of(exchange);
        recording.expect = Expected::of(&result, &heard.0.lock().unwrap());
        let mut text =
            serde_json::to_string_pretty(&recording).map_err(|error| error.to_string())?;
        text.push('\n');
        let out = argument("out")?;
        std::fs::write(out, text).map_err(|error| format!("{out}: {error}"))?;
        println!("Wrote {out}. Read it before committing it.");
        Ok(())
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> std::process::ExitCode {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime can be built");
    match runtime.block_on(record::run()) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(problem) => {
            eprintln!("{problem}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn main() {}
