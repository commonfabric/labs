/** Generated from harness-records.schema.json and index.json by deno task build. */

export type Methods = {
  "connect": { params: ConnectParams; result: ConnectResult };
  "describe": { params: DescribeParams; result: CapabilityDescription };
  "session.open": { params: SessionOpenParams; result: SessionResult };
  "session.get": { params: SessionParams; result: SessionResult };
  "session.list": { params: SessionListParams; result: SessionListResult };
  "session.close": { params: SessionParams; result: SessionResult };
  "turn.start": { params: TurnStartParams; result: TurnResult };
  "turn.message": { params: TurnMessageParams; result: TurnResult };
  "turn.cancel": { params: SessionParams; result: TurnResult };
  "events.read": { params: EventsReadParams; result: EventsReadResult };
  "events.follow": { params: EventsFollowParams; result: EventsFollowResult };
  "events.stop": { params: EventsStopParams; result: EventsStopResult };
  "export": { params: ExportParams; result: ExportResult };
  "file.put": { params: FilePutParams; result: FilePutResult };
};

export type EventFrame = { "event": SentEvent; "follow": RequestId };

export type NoticeFrame = { "follow": RequestId; "notice": Notice };

export type Response =
  & { "id": RequestId }
  & ({ "result": Record<string, unknown> } | { "error": ProtocolError });

export type ConnectParams = {
  "keys"?: Array<IdempotencyKey>;
  "secret"?: ConnectionSecret | null;
};

export type ConnectResult = { "sessions": Array<KeyedSession> };

export type DescribeParams = {
  "child_profiles"?: Record<string, Profile>;
  "profile"?: ProfileChoice | null;
};

export type CapabilityDescription = {
  "adapters": Array<string>;
  "enforcement_modes": Array<EnforcementMode>;
  "features": Array<string>;
  "loop_tools": Array<ToolName>;
  "methods": Array<string>;
  "profile"?: ProfileDescription | null;
  "providers": Array<string>;
  "repeatable_profile_fields": Array<string>;
  "schema": { "name": "CapabilityDescription"; "revision": number };
  "schemas": Array<SchemaRevision>;
};

export type SessionOpenParams = {
  "attribution"?: SuppliedAttribution | null;
  "caller"?: CallerRecord | null;
  "child_profiles"?: Record<string, Profile>;
  "credential_owner"?: string | null;
  "idempotency_key"?: IdempotencyKey | null;
  "profile": ProfileChoice;
  "prompt_confidentiality"?: Confidentiality;
};

export type SessionResult = { "session": SessionState };

export type SessionParams = {
  "resume"?: PromptDeclaration | null;
  "session": SessionId;
};

export type SessionListParams = Record<string, unknown>;

export type SessionListResult = { "sessions": Array<SessionSummary> };

export type TurnStartParams = {
  "idempotency_key"?: IdempotencyKey | null;
  "parts": Array<PromptPart>;
  "prompt_confidentiality"?: Confidentiality;
  "session": SessionId;
};

export type TurnResult = { "run": RunId; "turn": TurnId };

export type TurnMessageParams = {
  "parts": Array<PromptPart>;
  "prompt_confidentiality"?: Confidentiality;
  "session": SessionId;
};

export type EventsReadParams = {
  "ceiling"?: Label | null;
  "from": number;
  "limit"?: number | null;
  "session": SessionId;
};

export type EventsReadResult = { "events": Array<SentEvent>; "next": number };

export type EventsFollowParams = {
  "ceiling"?: Label | null;
  "from": number;
  "session": SessionId;
};

export type EventsFollowResult = Record<string, unknown>;

export type EventsStopParams = { "follow": RequestId };

export type EventsStopResult = { "next": number };

export type ExportParams = { "directory": string; "session": SessionId };

export type ExportResult = { "directory": string; "files": Array<string> };

export type FilePutParams = {
  "bytes": number;
  "media_type": string;
  "session": SessionId;
};

export type FilePutResult = { "file": Attachment };

export type SentEvent = ShownEvent | WithheldEvent;

export type RequestId = string;

export type Notice =
  & { "run": RunId; "session": SessionId }
  & (
    | { "body": { "attempt": AttemptId; "text": string }; "kind": "model-part" }
    | {
      "body": { "call": CallId; "input": InputSummary; "tool": string };
      "kind": "tool-call-started";
    }
    | { "body": { "call": CallId; "message": string }; "kind": "tool-progress" }
  );

export type ProtocolError = {
  "boundary"?: Boundary | null;
  "class": Class;
  "field"?: string | null;
  "message": string;
};

export type IdempotencyKey = string;

export type ConnectionSecret = string;

export type KeyedSession = { "key": IdempotencyKey; "session": SessionId };

export type Profile = {
  "attachments"?: AttachmentBounds | null;
  "ceiling": Label;
  "child_profiles"?: Array<ProfileName>;
  "context_replacement": ContextReplacement;
  "enforcement": EnforcementMode;
  "idle_ms"?: number | null;
  "instructions"?: string | null;
  "limits": Limits;
  "loop_tools"?: Array<LoopTool>;
  "model": ModelChoice;
  "mounts"?: Array<Mount>;
  "network": NetworkPosture;
  "owed_reminders"?: number | null;
  "owes"?: Array<ProfileOwed>;
  "pending_ms"?: number | null;
  "prompt_confidentiality"?: Confidentiality;
  "providers"?: Array<ProviderEntry>;
  "skills"?: Array<string>;
  "task"?: string | null;
  "working_directory": string;
};

export type ProfileChoice = { "name": ProfileName } | { "inline": Profile };

export type EnforcementMode =
  | "disabled"
  | "observe"
  | "enforce-explicit"
  | "enforce-strict";

export type ToolName = string;

export type ProfileDescription = {
  "child_profiles": Array<ChildProfileDescription>;
  "context_replacement": DescribedContextReplacement;
  "native_tools": Array<string>;
  "tools": Array<ToolName>;
  "tools_outside_sandbox": Array<ToolName>;
};

export type SchemaRevision = { "name": string; "revision": number };

export type SuppliedAttribution = {
  "agent"?: AttributionValue | null;
  "ci"?: AttributionValue | null;
  "command"?: AttributionValue | null;
  "dispatch"?: AttributionValue | null;
  "invoker"?: AttributionValue | null;
  "principal"?: AttributionValue | null;
  "service"?: AttributionValue | null;
  "session"?: AttributionValue | null;
};

export type CallerRecord = Record<string, unknown>;

export type Confidentiality = Array<Array<Atom>>;

export type SessionState = {
  "caller"?: CallerRecord | null;
  "ceiling": Label;
  "mode": EnforcementMode;
  "next_position": number;
  "opened": Timestamp;
  "parent"?: ParentRef | null;
  "profile"?: ProfileName | null;
  "reduced_assurance"?: Array<ReducedAssurance>;
  "run"?: RunState | null;
  "session": SessionId;
  "status": SessionStatus;
};

export type PromptDeclaration = { "promptConfidentiality"?: Confidentiality };

export type SessionId = string;

export type SessionSummary = {
  "opened": Timestamp;
  "profile"?: ProfileName | null;
  "run"?: RunId | null;
  "session": SessionId;
  "status": SessionStatus;
};

export type PromptPart = {
  "evidence"?: PromptEvidence | null;
  "label"?: Label | null;
  "role": PromptRole;
} & ({ "text": string } | { "image": Attachment });

export type RunId = string;

export type TurnId = string;

export type Label = {
  "confidentiality": Array<Array<Atom>>;
  "integrity": Array<IntegrityAtom>;
};

export type Attachment = {
  "bytes": number;
  "digest": Digest;
  "media_type": string;
};

export type ShownEvent =
  & {
    "id": EventId;
    "position": number;
    "run"?: RunId | null;
    "session": SessionId;
    "time": Timestamp;
    "turn"?: TurnId | null;
  }
  & (
    | { "body": SessionOpened; "kind": "session-opened" }
    | { "body": SessionClosed; "kind": "session-closed" }
    | { "body": SentTurnStarted; "kind": "turn-started" }
    | { "body": SentTurnMessage; "kind": "turn-message" }
    | { "body": CancelRequested; "kind": "cancel-requested" }
    | { "body": SentRunEnded; "kind": "run-completed" }
    | { "body": SentRunEnded; "kind": "run-failed" }
    | { "body": SentRunEnded; "kind": "run-cancelled" }
    | { "body": StatusChanged; "kind": "status-changed" }
    | { "body": ModelAttempt; "kind": "model-attempt" }
    | { "body": SentModelMessage; "kind": "model-message" }
    | { "body": SentToolCallOutcome; "kind": "tool-call-outcome" }
    | { "body": ToolDescribed; "kind": "tool-described" }
    | { "body": ChildStarted; "kind": "child-started" }
    | { "body": ChildCompleted; "kind": "child-completed" }
    | { "body": SentDecision; "kind": "decision" }
    | { "body": SentContextReplaced; "kind": "context-replaced" }
    | { "body": UsageRecord; "kind": "usage" }
  );

export type WithheldEvent = {
  "id": EventId;
  "kind": EventKind;
  "position": number;
  "run"?: RunId | null;
  "session": SessionId;
  "time": Timestamp;
  "turn"?: TurnId | null;
  "withheld": true;
};

export type AttemptId = string;

export type CallId = string;

export type InputSummary = { "bound": number; "bytes": number; "text": string };

export type Boundary =
  | "gateway"
  | "configuration"
  | "sandbox"
  | "mediator"
  | "tool"
  | "child"
  | "store"
  | "caller"
  | "run";

export type Class = string;

export type AttachmentBounds = {
  "max_bytes": number;
  "media_types": Array<string>;
};

export type ProfileName = string;

export type ContextReplacement = { "when": "never" } | {
  "share": number;
  "when": "at-share";
};

export type Limits = {
  "context_tokens"?: number | null;
  "cost"?: CostLimit | null;
  "elapsed_ms": number;
  "model_attempts": number;
  "model_requests": number;
  "output_bytes": number;
  "tool_calls": number;
};

export type LoopTool =
  | "finish"
  | "submit_result"
  | "report_progress"
  | "delegate";

export type ModelChoice = {
  "controls"?: Record<string, unknown>;
  "gateway": string;
  "model": string;
  "native_tools"?: Array<string>;
};

export type Mount = {
  "label"?: Label | null;
  "source": string;
  "target": string;
  "writable": boolean;
};

export type NetworkPosture = { "posture": "none" } | {
  "destinations": Array<string>;
  "posture": "constrained";
} | { "posture": "general" };

export type ProfileOwed = { "result": { "schema": unknown } } | {
  "receipt": { "name": string };
};

export type ProviderEntry = {
  "default_label"?: Label | null;
  "destination"?: Destination | null;
  "mediator"?: string | null;
  "name": ProviderName;
  "required": boolean;
  "source": ProviderSource;
  "tools": Array<ToolName>;
  "trust": TrustKind;
};

export type ChildProfileDescription = {
  "limits": DescribedLimits;
  "name": ProfileName;
  "network": DescribedNetwork;
  "return_schema"?: unknown;
  "skills"?: Array<string>;
  "tools": Array<ToolName>;
  "tools_outside_sandbox"?: Array<ToolName>;
};

export type DescribedContextReplacement = { "when": "never" } | {
  "share": number;
  "when": "at-share";
};

export type AttributionValue = string;

export type Atom =
  | { "user": string }
  | { "service": string }
  | { "displayable_to_user": string }
  | { "expires": number }
  | { "ttl": number }
  | { "module_policy": PolicyRef }
  | { "space_reader": { "principal": string; "space": Array<number> } }
  | "custody_seal"
  | { "runtime": { "environment": RuntimeEnvironment } }
  | { "redacted": { "digest": Array<number> } }
  | {
    "resource": {
      "class": string;
      "scope": Record<string, string>;
      "subject": string;
    };
  }
  | { "caveat": { "kind": string; "source": { "web_page": string } } };

export type Timestamp = number;

export type ParentRef = { "call": CallId; "run": RunId; "session": SessionId };

export type ReducedAssurance = { "mode": EnforcementMode; "reason": "mode" } | {
  "provider": ProviderName;
  "reason": "unvouched-provider";
} | { "reason": "general-network" };

export type RunState = {
  "calls"?: Array<CallInFlight>;
  "parts": Array<SentPart>;
  "run": RunId;
  "status": RunStatus;
  "turn": TurnId;
};

export type SessionStatus = "open" | "closed" | "failed";

export type PromptEvidence = {
  "influence": PromptSlotInfluence;
  "label": Label;
  "source": string;
};

export type PromptRole = "direct-command" | "context" | "quote";

export type IntegrityAtom =
  | { "transformed_by": { "chain": Array<Operation> } }
  | { "policy_certified": { "enforcer"?: Atom | null; "policy_id": string } }
  | { "authored_by": { "message_id"?: string | null; "sender": string } }
  | { "external_ingest": ExternalIngest }
  | {
    "network_provenance": {
      "code_hash"?: string | null;
      "host": string;
      "tls": boolean;
    };
  }
  | { "runtime_image": { "image_hash": string } }
  | { "represents_principal": { "subject": string } }
  | { "authored_for": { "delegate": string; "principal": string } }
  | { "prompt_slot_influence": PromptSlotInfluence }
  | {
    "release_decided": {
      "declassifier": string;
      "intent_id": string;
      "site": string;
      "value_digest": string;
    };
  }
  | {
    "answer_released": {
      "intent_id": string;
      "person": string;
      "site": string;
      "structure_digest": string;
    };
  }
  | {
    "need_released": {
      "basis": string;
      "browsing_scope": string;
      "intent_id": string;
      "need": string;
      "value_digest": string;
    };
  }
  | {
    "fetch_prompt_covered": {
      "conversation": string;
      "intent_id": string;
      "text_digest": string;
    };
  }
  | {
    "generalized": {
      "by": string;
      "input_digest": string;
      "level": string;
      "value_digest": string;
    };
  };

export type Digest = string;

export type SessionOpened = { "profile"?: ProfileName | null };

export type SessionClosed = Record<string, unknown>;

export type SentTurnStarted = {
  "parts": Array<SentPart>;
  "run": RunId;
  "turn": TurnId;
};

export type SentTurnMessage = {
  "parts": Array<SentPart>;
  "source": MessageSource;
};

export type CancelRequested = Record<string, unknown>;

export type SentRunEnded = { "report": SentReport };

export type StatusChanged = { "status": RunStatus };

export type ModelAttempt = {
  "adapter": string;
  "attempt": AttemptId;
  "ended": Timestamp;
  "gateway": string;
  "model": string;
  "number": number;
  "result": AttemptResult;
  "started": Timestamp;
  "step": number;
};

export type SentModelMessage = {
  "attempt": AttemptId;
  "calls"?: Array<ModelCall>;
  "response": ResponseId;
  "text"?: string | null;
};

export type SentToolCallOutcome = { "record": SentToolCall };

export type ToolDescribed = {
  "descriptor": ToolDescriptor;
  "provider": ProviderName;
  "sink_changed"?: boolean;
};

export type ChildStarted = {
  "child": ChildRecord;
  "exceeding"?: Exceeding | null;
  "listed"?: Array<Atom>;
};

export type ChildCompleted = { "child": ChildRecord };

export type SentDecision = {
  "check": Check;
  "class"?: Class | null;
  "reason"?: string | null;
  "subject": Subject;
  "verdict": Verdict;
  "warning"?: string | null;
};

export type SentContextReplaced = {
  "method": ReplacementMethod;
  "summary"?: string | null;
};

export type UsageRecord = { "source": UsageSource; "usage": Usage };

export type EventId = string;

export type EventKind =
  | "session-opened"
  | "session-closed"
  | "turn-started"
  | "turn-message"
  | "cancel-requested"
  | "run-completed"
  | "run-failed"
  | "run-cancelled"
  | "status-changed"
  | "model-attempt"
  | "model-message"
  | "tool-call-outcome"
  | "tool-described"
  | "child-started"
  | "child-completed"
  | "decision"
  | "context-replaced"
  | "usage";

export type CostLimit = { "amount": number; "currency": string };

export type Destination = { "kind": "open-internet" } | {
  "kind": "tool-endpoint";
} | { "kind": "site"; "site": string };

export type ProviderName = string;

export type ProviderSource = {
  "built_in": { "provider": string; "settings"?: Record<string, unknown> };
} | { "tool_endpoint": ToolEndpoint };

export type TrustKind = "mediator" | "labeled-by-origin" | "unvouched";

export type DescribedLimits = {
  "context_tokens"?: number | null;
  "cost"?: Money | null;
  "elapsed_ms": number;
  "model_attempts": number;
  "model_requests": number;
  "output_bytes": number;
  "tool_calls": number;
};

export type DescribedNetwork = { "posture": "none" } | {
  "destinations": Array<string>;
  "posture": "constrained";
} | { "posture": "general" };

export type PolicyRef = {
  "digest": Array<number>;
  "module": Array<number>;
  "space": Array<number>;
  "symbol": string;
};

export type RuntimeEnvironment = {
  "app_id"?: string | null;
  "attestation"?: string | null;
  "device_id": string;
  "kind": "local";
  "platform"?: string | null;
} | {
  "attestation": string;
  "image_hash": string;
  "kind": "confidential";
  "provider": string;
  "tee": string;
} | {
  "attestation"?: string | null;
  "image_hash"?: string | null;
  "kind": "server";
  "operator": string;
};

export type CallInFlight = {
  "call": CallId;
  "input": InputSummary;
  "pending"?: PendingOn | null;
  "started": Timestamp;
  "tool": string;
};

export type SentPart =
  & { "role": PromptRole }
  & ({ "text": string } | { "image": Attachment });

export type RunStatus =
  | { "status": "created" }
  | { "status": "running" }
  | { "awaited": Array<Awaited>; "status": "awaiting" }
  | { "status": "completed" }
  | { "status": "failed" }
  | { "status": "cancelled" };

export type PromptSlotInfluence = {
  "event_id"?: string | null;
  "kernel_name": string;
  "role": "direct-command" | "context" | "quote";
  "slot_digest": Array<number>;
  "snapshot_digest"?: Array<number> | null;
  "subject": string;
  "surface": string;
  "target_path"?: string | null;
  "value_digest": Array<number>;
};

export type Operation = {
  "verified": { "code_hash": Array<number>; "operation": string };
} | "custody_seal";

export type ExternalIngest = {
  "audience": string;
  "channel": string;
  "received_at": string;
  "value_digest": string;
} | {
  "kind": "fetch";
  "pinned_source": { "commit_sha": string; "url": string };
  "received_at": string;
  "value_digest": string;
} | {
  "final_url": string;
  "received_at": string;
  "url": string;
  "value_digest": string;
} | {
  "audience": string;
  "endpoint": string;
  "received_at": string;
  "skill": string;
  "value_digest": string;
};

export type MessageSource = "caller" | "loop";

export type SentReport = {
  "children"?: Array<ChildRecord>;
  "ended": Timestamp;
  "mode": EnforcementMode;
  "outcome": SentRunOutcome;
  "reduced_assurance"?: Array<ReducedAssurance>;
  "resources"?: Array<SentCallResource>;
  "run": RunId;
  "session": SessionId;
  "started": Timestamp;
  "turn": TurnId;
  "usage": RunUsage;
};

export type AttemptResult = { "response": ResponseId; "state": "responded" } | {
  "class": Class;
  "retried": boolean;
  "state": "failed";
};

export type ModelCall = {
  "call": CallId;
  "input": InputSummary;
  "tool": string;
};

export type ResponseId = string;

export type SentToolCall = {
  "call": CallId;
  "decisions"?: Array<SentDecision>;
  "delegate"?: CallId | null;
  "effect"?: EffectClass | null;
  "ended": Timestamp;
  "input": InputSummary;
  "ordinal": number;
  "outcome": ShownOutcome;
  "provider"?: ProviderName | null;
  "receipts"?: Array<string>;
  "response": ResponseId;
  "started": Timestamp;
  "tool": string;
};

export type ToolDescriptor = {
  "concurrent": boolean;
  "description": string;
  "effect": ToolEffect;
  "input_schema": unknown;
  "name": ToolName;
  "owes"?: Array<Owed>;
  "references"?: Array<ReferencePosition>;
  "repeatable_for_ms"?: number | null;
  "runs_in": RunsIn;
  "title": string;
  "view_bytes"?: number | null;
};

export type ChildRecord = {
  "call": CallId;
  "profile": ProfileName;
  "records": string;
  "run": RunId;
  "session": SessionId;
  "state"?: TerminalState | null;
};

export type Exceeding = { "for": "release"; "person": string } | {
  "for": "run";
  "person": string;
};

export type Check = "gate" | "ceiling" | "destination";

export type Subject =
  | { "call": CallId }
  | "prompt"
  | { "prompt_part": number }
  | { "handle": Handle }
  | { "child": ProfileName }
  | { "model_request": AttemptId };

export type Verdict = "allowed" | "refused" | "withheld" | "gap";

export type ReplacementMethod = "service" | "summary";

export type UsageSource = {
  "adapter": string;
  "attempt": AttemptId;
  "kind": "attempt";
} | { "call": CallId; "kind": "call"; "provider": ProviderName };

export type Usage = {
  "estimate_gap"?: CostGap | null;
  "estimated_cost"?: CostEstimate | null;
  "model": string;
  "observed_model"?: string | null;
  "reported_cost"?: Money | null;
  "tokens": TokenCounts;
};

export type ToolEndpoint = {
  "caller"?: Record<string, unknown> | null;
  "connect": EndpointAddress;
  "secret": { "value": string };
  "spaces"?: Array<string>;
};

export type Money = { "amount": number; "currency": string };

export type PendingOn = "person" | "provider";

export type Awaited = { "call": CallId; "on": PendingOn };

export type SentRunOutcome =
  | {
    "ending": Ending;
    "message"?: string | null;
    "result"?: unknown;
    "state": "completed";
  }
  | { "failure": SentFailure; "state": "failed" }
  | { "state": "cancelled" };

export type SentCallResource = { "call": CallId; "resource": SentResource };

export type RunUsage = {
  "direct": UsageTotal;
  "tool_calls": UsageTotal;
  "with_children": UsageTotal;
};

export type EffectClass = "read" | "change" | "external";

export type ShownOutcome = {
  "disposition": Disposition;
  "view"?: ShownView | null;
};

export type ToolEffect = "read" | "change" | "external" | "by-input";

export type Owed = { "result": { "schema": unknown } } | {
  "receipt": { "name": string };
};

export type ReferencePosition = { "kind"?: string | null; "pointer": string };

export type RunsIn = "sandbox" | "process" | "service";

export type TerminalState = "completed" | "failed" | "cancelled";

export type Handle = string;

export type CostGap =
  | "no-records"
  | "incomplete-coverage"
  | "unsupported-pricing"
  | "missing-detail"
  | "invalid-counters"
  | "incompatible";

export type CostEstimate = {
  "amount": number;
  "currency": string;
  "price_table": string;
  "price_table_version": string;
};

export type TokenCounts = {
  "cache_read"?: number | null;
  "cache_write"?: number | null;
  "input"?: number | null;
  "output"?: number | null;
  "reasoning"?: number | null;
};

export type EndpointAddress = { "unix": string } | { "loopback": string };

export type Ending = "completed" | "question" | "gave-up";

export type SentFailure = {
  "boundary": Boundary;
  "class": Class;
  "limit"?: LimitName | null;
  "message": string;
  "owed"?: Array<Owed>;
};

export type SentResource = {
  "kind": string;
  "removal": string;
  "retention": string;
};

export type UsageTotal = {
  "estimated_cost": EstimateTotal;
  "records": number;
  "reported_cost": CostTotal;
  "tokens"?: Array<TokenTotal>;
};

export type Disposition =
  | { "state": "ok" }
  | { "class": Class; "correctable": boolean; "state": "failed" }
  | { "class": Class; "state": "refused" }
  | { "class": Class; "state": "withheld" }
  | { "on": PendingOn; "state": "pending" };

export type ShownView = {
  "attachments"?: Array<Attachment>;
  "cut"?: Cut | null;
  "fields"?: unknown;
  "text": string;
};

export type LimitName =
  | "model-requests"
  | "tool-calls"
  | "elapsed-time"
  | "output-bytes"
  | "context-size"
  | "cost";

export type EstimateTotal = { "total": CostEstimate } | { "absent": CostGap };

export type CostTotal = { "total": Money } | { "absent": CostGap };

export type TokenTotal = {
  "records": number;
  "source": CounterSource;
  "tokens": TokenCounts;
};

export type Cut = { "shown_bytes": number; "whole_bytes": number };

export type CounterSource = { "adapter": string } | {
  "provider": ProviderName;
};
