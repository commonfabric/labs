//! Tool descriptors, guest commands and the views of their results.

use commonfabric_core_kernel::join_labels;
use harness_loop::{Call, Fault};
use harness_records::{
    Attachment, Class, Content, DescribedTool, Disposition, Label, ModelView, RunsIn, SourceRead,
    Span, ToolDescriptor, ToolEffect, ToolName, ToolOutcome,
};
use serde_json::{Value, json};

use super::mounts::Mounts;

/// All arguments are data. Only the shell tool interprets a command.
pub(super) fn describe(name: &ToolName, network: bool, terminals: bool) -> Option<DescribedTool> {
    let path = json!({"type":"string","minLength":1});
    let (description, effect, properties, required) = match name.as_str() {
        "bash" => (
            if terminals {
                "Run a shell command, optionally in a named terminal."
            } else {
                "Run a shell command."
            },
            if network {
                ToolEffect::External
            } else {
                ToolEffect::Change
            },
            if terminals {
                json!({"command":path,"terminal":{"type":"string","minLength":1,"maxLength":32}})
            } else {
                json!({"command":path})
            },
            vec!["command"],
        ),
        "read_file" => (
            "Read a text file.",
            ToolEffect::Read,
            json!({"path":path}),
            vec!["path"],
        ),
        "view_image" => (
            "Attach an image from a file.",
            ToolEffect::Read,
            json!({"path":path}),
            vec!["path"],
        ),
        "write_file" => (
            "Write the complete contents of a file.",
            ToolEffect::Change,
            json!({"path":path,"content":{"type":"string"}}),
            vec!["path", "content"],
        ),
        "edit_file" => (
            "Apply exact replacements in order.",
            ToolEffect::Change,
            json!({"path":path,"edits":{"type":"array","minItems":1,"items":{
                "type":"object","properties":{"oldText":path,"newText":{"type":"string"},"replaceAll":{"type":"boolean"}},
                "required":["oldText","newText"],"additionalProperties":false
            }}}),
            vec!["path", "edits"],
        ),
        _ => return None,
    };
    Some(DescribedTool {
        sink: None,
        label: Some(Label::default()),
        descriptor: ToolDescriptor {
            name: name.clone(),
            title: name.to_string(),
            description: description.into(),
            input_schema: json!({"type":"object","properties":properties,"required":required,"additionalProperties":false}),
            effect,
            references: vec![],
            concurrent: false,
            repeatable_for_ms: None,
            runs_in: RunsIn::Sandbox,
            owes: vec![],
            view_bytes: Some(65536),
        },
    })
}

pub(super) struct Request {
    pub args: Vec<String>,
    pub stdin: Vec<u8>,
    pub terminal: Option<String>,
    pub label: Label,
}

impl Request {
    /// The shell has the whole table in reach. Seed its process with the
    /// labels of those mounts before its first possible write. A file
    /// operation walks just one mount and takes that mount's label.
    pub fn new(
        tool: &str,
        input: &Value,
        context: &harness_records::CallContext,
        mounts: &Mounts,
    ) -> Result<Self, Refusal> {
        let terminal = input
            .get("terminal")
            .and_then(Value::as_str)
            .map(String::from);
        let mut label = context.conversation.clone();
        let mut stdin = Vec::new();
        let args = if tool == "bash" {
            let command = input["command"].as_str().ok_or(Refusal::Command)?;
            if command.contains('\0') {
                return Err(Refusal::Command);
            }
            if terminal.as_ref().is_some_and(|s| !valid_terminal(s)) {
                return Err(Refusal::TerminalName);
            }
            for mount in &mounts.entries {
                if let Some(extra) = &mount.label {
                    label = join_labels(&label.0, &extra.0).into();
                }
            }
            if terminal.is_some() {
                // The final NUL-delimited path is untrusted guest data. It
                // only selects the next exec's cwd in this same container.
                vec![
                    "/bin/sh".into(),
                    "-c".into(),
                    r#"trap 'printf "\000%s\000" "$PWD"' EXIT; eval "$1""#.into(),
                    "sh".into(),
                    command.into(),
                ]
            } else {
                vec!["/bin/sh".into(), "-c".into(), command.into()]
            }
        } else {
            let change = matches!(tool, "write_file" | "edit_file");
            let (mount, path) = mounts
                .file(input["path"].as_str().ok_or(Refusal::Path)?, change)
                .ok_or(Refusal::Path)?;
            if let Some(extra) = &mount.label {
                label = join_labels(&label.0, &extra.0).into();
            }
            stdin = serde_json::to_vec(input).map_err(|_| Refusal::Command)?;
            vec![
                "/usr/bin/python3".into(),
                "-I".into(),
                "-S".into(),
                "-c".into(),
                include_str!("file.py").into(),
                tool.to_string(),
                mount.target.clone(),
                path.to_str().ok_or(Refusal::Path)?.to_owned(),
            ]
        };
        Ok(Self {
            args,
            stdin,
            terminal,
            label,
        })
    }
}

fn valid_terminal(s: &str) -> bool {
    s.len() <= 32
        && s.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

pub(super) struct Output {
    pub code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub label: Option<Label>,
}

#[derive(Debug)]
pub(super) enum Refusal {
    Path,
    Command,
    TerminalName,
    Terminal,
    Limit,
    Label,
    Attestation,
}

impl Refusal {
    pub fn outcome(self) -> ToolOutcome {
        let (class, reason) = match self {
            Self::Path => (
                Class::invalid(),
                "The path is unavailable for this operation on the mounted files.",
            ),
            Self::Command => (Class::invalid(), "The sandbox command is invalid."),
            Self::TerminalName => (
                Class::invalid(),
                "Use a terminal name of up to 32 ASCII letters, digits, dots, underscores or hyphens, starting with a letter or digit.",
            ),
            Self::Terminal => (
                Class::unsupported(),
                "This sandbox profile does not support named terminals.",
            ),
            Self::Limit => (
                Class::new("limit").unwrap(),
                "The sandbox already has eight open terminals.",
            ),
            Self::Label => (
                Class::label(),
                "The input label exceeds the session or network limit.",
            ),
            Self::Attestation => (
                Class::evidence(),
                "The terminal did not attest to public reads.",
            ),
        };
        refusal(class, reason)
    }
}

fn refused(reason: &str) -> ToolOutcome {
    refusal(Class::invalid(), reason)
}

fn refusal(class: Class, reason: &str) -> ToolOutcome {
    let mut outcome = ToolOutcome::of(Disposition::Refused { class });
    outcome.label = Some(Label::default());
    outcome.view = Some(ModelView {
        text: vec![Span::Text(reason.into())],
        ..Default::default()
    });
    outcome
}

fn image_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    }
}

impl Output {
    pub fn take_cwd(&mut self) -> Option<String> {
        let bytes = self.stdout.strip_suffix(&[0])?;
        let mark = bytes.iter().rposition(|b| *b == 0)?;
        let path = std::str::from_utf8(&bytes[mark + 1..]).ok()?.to_owned();
        self.stdout.truncate(mark);
        path.starts_with('/').then_some(path)
    }

    pub async fn outcome(self, call: Call<'_>) -> Result<ToolOutcome, Fault> {
        let shell = call.tool.as_str() == "bash";
        let file = |bytes: &[u8]| {
            let path = call.input["path"].as_str().unwrap_or_default();
            SourceRead::file(path.into(), bytes)
        };
        let mut out = if !shell && self.code != 0 {
            refused(if self.code == 74 {
                "An edit did not match uniquely."
            } else {
                "The file is unavailable."
            })
        } else if call.tool.as_str() == "view_image" {
            if let Some(kind) = image_type(&self.stdout) {
                let source = file(&self.stdout);
                let file = call.files.put(self.stdout, Some(kind.into())).await?;
                let mut out = ToolOutcome::of(Disposition::Ok);
                out.view = Some(ModelView {
                    attachments: vec![Attachment {
                        digest: file.digest.clone(),
                        media_type: kind.into(),
                        bytes: file.bytes,
                    }],
                    ..Default::default()
                });
                out.raw = Some(Content::File(file));
                out.sources = vec![source];
                out
            } else {
                refused("The file is not a supported image.")
            }
        } else {
            let stdout = String::from_utf8_lossy(&self.stdout);
            let stderr = String::from_utf8_lossy(&self.stderr);
            let text = if shell {
                format!("{stdout}{stderr}\nExit code: {}", self.code)
            } else if call.tool.as_str() == "read_file" {
                stdout.into_owned()
            } else {
                "Done.".into()
            };
            let mut out = ToolOutcome::of(if self.code == 0 {
                Disposition::Ok
            } else {
                Disposition::Failed {
                    class: Class::invalid(),
                    correctable: true,
                }
            });
            out.raw = Some(if text.len() > 65536 {
                Content::File(
                    call.files
                        .put(text.as_bytes().to_vec(), Some("text/plain".into()))
                        .await?,
                )
            } else {
                Content::Inline(json!(text))
            });
            if call.tool.as_str() == "read_file" {
                out.sources = vec![SourceRead {
                    // Bytes that are not text were replaced.
                    whole: text.as_bytes() == self.stdout,
                    ..file(&self.stdout)
                }];
            }
            out.view = Some(ModelView {
                text: vec![Span::Text(text)],
                ..Default::default()
            });
            out
        };
        out.label = self.label;
        Ok(out)
    }
}
