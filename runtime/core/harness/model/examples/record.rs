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
//! response with its identifiers and times left out. An exchange with no
//! response, or with one that repeats the credential, is not written. A
//! request that holds the credential is refused before it is sent. Read
//! the file before committing it, because it holds whatever the model wrote.

#[cfg(not(target_arch = "wasm32"))]
mod record {
    use std::{
        collections::BTreeMap,
        fs::File,
        io::Write as _,
        num::NonZeroU32,
        path::PathBuf,
        sync::{Arc, Mutex},
    };

    use harness_loop::{Attachments, Canceled, Fault, Gateways, ModelRequest, Parts, Purpose};
    use harness_model::{
        Configuration, CredentialFile, Exchange, ModelGateways, ProcessEnvironment, Tap,
        recording::{Recorder, Recording},
    };
    use harness_records::{AttemptId, Boundary, Class, Digest, RunId, SessionId};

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
        fn arrived(&self) {}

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

    /// The options of the program, each with whether it has to be given.
    const OPTIONS: [(&str, bool); 6] = [
        ("configuration", true),
        ("credentials", true),
        ("request", true),
        ("source", true),
        ("out", true),
        ("owner", false),
    ];

    /// Reads the options. Every one that has to be given is, and no other
    /// is taken, so the program stops before it sends anything.
    fn options(
        mut arguments: impl Iterator<Item = String>,
    ) -> Result<BTreeMap<String, String>, String> {
        let mut read = BTreeMap::new();
        while let Some(argument) = arguments.next() {
            let name = argument
                .strip_prefix("--")
                .filter(|name| OPTIONS.iter().any(|(option, _)| option == name))
                .ok_or_else(|| format!("`{argument}` is not an option"))?;
            let value = arguments
                .next()
                .filter(|value| !value.is_empty())
                .ok_or_else(|| format!("`--{name}` has no value"))?;
            if read.insert(name.to_owned(), value).is_some() {
                return Err(format!("`--{name}` is given twice"));
            }
        }
        for (name, needed) in OPTIONS {
            if needed && !read.contains_key(name) {
                return Err(format!("`--{name}` is not given"));
            }
        }
        Ok(read)
    }

    /// A file beside `out` that the recording is written to, and that is
    /// then renamed to it. It is made before the request is sent, so a
    /// place that cannot be written to costs nothing.
    struct Out {
        path: PathBuf,
        temporary: PathBuf,
        file: File,
    }

    impl Out {
        fn new(path: &str) -> Result<Self, String> {
            let path = PathBuf::from(path);
            let Some(name) = path.file_name().filter(|_| !path.is_dir()) else {
                return Err(format!("{} is not the path of a file", path.display()));
            };
            let mut temporary = name.to_owned();
            temporary.push(".new");
            let temporary = path.with_file_name(temporary);
            let file = File::create_new(&temporary)
                .map_err(|error| format!("{}: {error}", temporary.display()))?;
            Ok(Self {
                path,
                temporary,
                file,
            })
        }

        fn write(mut self, text: &str) -> Result<(), String> {
            self.file
                .write_all(text.as_bytes())
                .and_then(|()| std::fs::rename(&self.temporary, &self.path))
                .map_err(|error| format!("{}: {error}", self.path.display()))
        }
    }

    impl Drop for Out {
        fn drop(&mut self) {
            // After the rename there is nothing left to remove.
            let _ = std::fs::remove_file(&self.temporary);
        }
    }

    fn read_json<T: serde::de::DeserializeOwned>(path: &str) -> Result<T, String> {
        let text = std::fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
        serde_json::from_str(&text).map_err(|error| format!("{path}: {error}"))
    }

    pub async fn run() -> Result<(), String> {
        // Everything the program is given is checked before the request is
        // sent, because the request is billed.
        let options = options(std::env::args().skip(1))?;
        let option = |name: &str| options[name].as_str();
        let configuration: Configuration = read_json(option("configuration"))?;
        let kept = Arc::new(Kept::default());
        let gateways = ModelGateways::new(
            &configuration,
            CredentialFile::new(option("credentials")),
            Arc::new(ProcessEnvironment),
        )
        .map_err(|fault| fault.message)?
        .with_tap(kept.clone());
        let owner = options.get("owner").map(String::as_str);
        let recorder = Recorder::new(
            read_json::<Recording>(option("request"))?,
            &gateways,
            owner,
            option("source"),
        )?;
        let request = recorder.request();
        let gateway = gateways
            .gateway(&request.model, owner)
            .map_err(|fault| fault.message)?;
        let out = Out::new(option("out"))?;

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
                    owed_result: None,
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
        let recording = recorder.finish(exchange, &result, &heard.0.lock().unwrap())?;
        let mut text =
            serde_json::to_string_pretty(&recording).map_err(|error| error.to_string())?;
        text.push('\n');
        out.write(&text)?;
        println!("Wrote {}. Read it before committing it.", option("out"));
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn read(arguments: &[&str]) -> Result<BTreeMap<String, String>, String> {
            options(arguments.iter().map(|argument| (*argument).to_owned()))
        }

        #[test]
        fn every_option_is_checked_before_anything_is_sent() {
            let whole = [
                "--configuration",
                "a",
                "--credentials",
                "b",
                "--request",
                "c",
                "--source",
                "d",
                "--out",
                "e",
            ];
            assert_eq!(read(&whole).unwrap()["out"], "e");
            for given in 0..5 {
                let mut lacking = whole.to_vec();
                lacking.drain(given * 2..given * 2 + 2);
                let problem = read(&lacking).unwrap_err();
                assert_eq!(problem, format!("`{}` is not given", whole[given * 2]));
            }
            assert!(read(&["--other", "x"]).unwrap_err().contains("--other"));
            assert!(read(&["--out"]).unwrap_err().contains("no value"));
            assert!(read(&["--out", ""]).unwrap_err().contains("no value"));
            let twice = [&whole[..], &["--out", "f"]].concat();
            assert!(read(&twice).unwrap_err().contains("twice"));
        }

        #[test]
        fn a_place_that_cannot_be_written_to_is_refused_and_nothing_is_left() {
            let home = tempfile::tempdir().unwrap();
            let path = |name: &str| home.path().join(name).to_str().unwrap().to_owned();
            assert!(Out::new(home.path().to_str().unwrap()).is_err());
            assert!(Out::new(&path("missing/a.json")).is_err());
            drop(Out::new(&path("a.json")).unwrap());
            assert_eq!(std::fs::read_dir(home.path()).unwrap().count(), 0);
            Out::new(&path("a.json")).unwrap().write("{}").unwrap();
            assert_eq!(std::fs::read_to_string(path("a.json")).unwrap(), "{}");
            assert_eq!(std::fs::read_dir(home.path()).unwrap().count(), 1);
        }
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
