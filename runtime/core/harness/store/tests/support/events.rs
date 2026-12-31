//! Sessions and events shared by store and SQLite boundary tests.

use super::store::{Created, NewEvent, NewSession, Store};
use harness_records::*;
use serde_json::Map;
use std::fs;

pub fn snapshot(id: &str, key: Option<&str>) -> Snapshot {
    Snapshot {
        skill_owner: None,
        prompt_from_request: false,
        schema: Stamp::current(),
        session: id.into(),
        opened: Timestamp(1),
        idempotency_key: key.map(IdempotencyKey::from),
        profile_name: None,
        profile: Profile {
            prompt_confidentiality: None,
            instructions: None,
            model: ModelChoice {
                gateway: "gateway".into(),
                model: "model".into(),
                controls: Map::new(),
                native_tools: Vec::new(),
            },
            limits: Limits {
                model_requests: 10,
                tool_calls: 10,
                elapsed_ms: 1000,
                output_bytes: 1000,
                model_attempts: std::num::NonZeroU32::MIN,
                context_tokens: None,
                cost: None,
            },
            ceiling: Label::default(),
            enforcement: EnforcementMode::EnforceExplicit,
            context_replacement: ContextReplacement::Never {},
            providers: Vec::new(),
            loop_tools: Vec::new(),
            child_profiles: Vec::new(),
            mounts: Vec::new(),
            working_directory: "/".into(),
            network: NetworkPosture::None {},
            skills: Vec::new(),
            owes: Vec::new(),
            owed_reminders: None,
            attachments: None,
            idle_ms: None,
            pending_ms: None,
            child_runs_at_once: None,
        },
        model: ModelSnapshot {
            gateway: "gateway".into(),
            adapter: "adapter".into(),
            format: harness_records::WireFormat::Responses,
            model: "model".into(),
            context_tokens: None,
            native_tools: Vec::new(),
            controls: Map::new(),
            compacts: false,
        },
        credential: CredentialBinding {
            owner: "owner".into(),
            source: "source".into(),
            account: None,
        },
        workspace: "/workspace".into(),
        providers: Vec::new(),
        tools: Vec::new(),
        reduced_assurance: Vec::new(),
        attribution: Attribution::default(),
        parent: None,
        caller: None,
        child_profiles: std::collections::BTreeMap::new(),
    }
}

pub fn new_event(body: EventBody) -> NewEvent {
    NewEvent {
        time: Timestamp(2),
        turn: None,
        run: None,
        body,
        labels: None,
    }
}

pub fn new_session(id: &str, key: Option<&str>) -> NewSession {
    NewSession {
        snapshot: snapshot(id, key),
        opened: new_event(EventBody::SessionOpened(SessionOpened { profile: None })),
        salt: None,
    }
}

/// A model's message whose text is `bytes` long.
pub fn message(bytes: usize) -> NewEvent {
    new_event(EventBody::ModelMessage(ModelMessage {
        response: "response".into(),
        attempt: "attempt".into(),
        text: Some("m".repeat(bytes)),
        calls: Vec::new(),
        raw: None,
    }))
}

/// A tool call's outcome whose view is `bytes` long.
pub fn outcome(bytes: usize) -> NewEvent {
    new_event(EventBody::ToolCallOutcome(Box::new(ToolCallOutcome {
        record: ToolCallRecord {
            call: "call".into(),
            response: "response".into(),
            ordinal: 0,
            tool: "tool".into(),
            provider: None,
            effect: None,
            input: InputSummary {
                text: "{}".into(),
                bytes: 2,
                bound: 256,
            },
            outcome: ShownOutcome {
                disposition: Disposition::Ok,
                view: Some(ShownView {
                    text: "o".repeat(bytes),
                    fields: None,
                    attachments: Vec::new(),
                    cut: None,
                }),
            },
            started: Timestamp(2),
            ended: Timestamp(3),
            decisions: Vec::new(),
            delegate: None,
            receipts: Vec::new(),
        },
        raw: None,
    })))
}

pub fn work_root() -> tempfile::TempDir {
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    builder.tempdir().unwrap()
}

pub async fn opened(store: &Store, id: &str) -> SessionId {
    let created = store.create(new_session(id, None)).await.unwrap();
    assert!(matches!(created, Created::New(_)));
    id.into()
}
