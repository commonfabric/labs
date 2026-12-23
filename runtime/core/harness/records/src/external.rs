//! The bodies of the external tools protocol (TOOL-40): HTTP with JSON
//! bodies, by which a program outside the harness supplies tools.
//!
//! | Request | Body | Returns |
//! | --- | --- | --- |
//! | `GET /tools` | none | `ToolList` |
//! | `GET /health` | none | `Health` |
//! | `POST /calls` | `CallRequest` | `ToolOutcome` |
//! | `GET /calls/{id}` | none | `ToolOutcome` |
//! | `GET /calls/{id}/attachments/{digest}` | none | the attachment's bytes |
//! | `DELETE /calls/{id}` | none | none |
//!
//! An endpoint that refuses a request returns an `EndpointError`. The
//! endpoint's secret travels with every request and is in no body
//! (TOOL-41).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{
    ids::{Class, ToolName},
    label::Label,
    tool::{CallContext, DescribedTool},
};

/// The header that carries a tool endpoint's secret with every request
/// (TOOL-41).
pub const ENDPOINT_SECRET_HEADER: &str = "Authorization";

/// The scheme the secret's header states before the secret, with one space
/// between them (TOOL-41).
pub const ENDPOINT_SECRET_SCHEME: &str = "Bearer";

/// One request of the external tools protocol, with the names of the
/// schemas of its bodies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EndpointRequest {
    /// The HTTP method.
    pub method: &'static str,
    /// The path, where `{id}` is a call's identifier and `{digest}` the
    /// digest of an attachment of its outcome.
    pub path: &'static str,
    /// The schema of the request's body, where it has one.
    pub body: Option<&'static str>,
    /// The schema of the body of a response that does not refuse, where it
    /// has one. An attachment's bytes have none.
    pub returns: Option<&'static str>,
}

/// The requests of the external tools protocol (TOOL-40).
pub const ENDPOINT_REQUESTS: &[EndpointRequest] = &[
    EndpointRequest {
        method: "GET",
        path: "/tools",
        body: None,
        returns: Some("ToolList"),
    },
    EndpointRequest {
        method: "GET",
        path: "/health",
        body: None,
        returns: Some("Health"),
    },
    EndpointRequest {
        method: "POST",
        path: "/calls",
        body: Some("CallRequest"),
        returns: Some("ToolOutcome"),
    },
    EndpointRequest {
        method: "GET",
        path: "/calls/{id}",
        body: None,
        returns: Some("ToolOutcome"),
    },
    EndpointRequest {
        method: "GET",
        path: "/calls/{id}/attachments/{digest}",
        body: None,
        returns: None,
    },
    EndpointRequest {
        method: "DELETE",
        path: "/calls/{id}",
        body: None,
        returns: None,
    },
];

/// The body `GET /tools` returns: the endpoint's descriptors, each with the
/// label of its description where the endpoint states one, which the
/// harness reads once when the session is accepted (TOOL-42).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ToolList {
    /// The descriptors.
    pub tools: Vec<DescribedTool>,
}

/// A value the session holds and its model may not be shown, which a call
/// passes by its handle (AGENT-38). A referent of the value is written
/// `[reference]` in its text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PassedValue {
    /// The reference position of the input the value stands at, as a JSON
    /// Pointer. The input holds the handle's identity there.
    pub pointer: String,
    /// The value's label. An endpoint that changes something with the value
    /// attaches it (TOOL-9, AH-CFC-18).
    pub label: Label,
    /// The value's text.
    pub text: String,
    /// The value's typed fields.
    #[serde(
        default,
        deserialize_with = "crate::raw::present",
        skip_serializing_if = "Option::is_none"
    )]
    pub fields: Option<Value>,
}

/// The body of `POST /calls`: the call's context, a tool's name, and the
/// input.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CallRequest {
    /// Present only for commands whose host declared a sink.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ifc: Option<crate::WriteLabel>,
    /// The call's context.
    pub context: CallContext,
    /// The tool's name.
    pub tool: ToolName,
    /// The input, with the referent's address at each reference position the
    /// endpoint's entry admits (TOOL-43).
    pub input: Value,
    /// The values the call passes by handle.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<PassedValue>,
    /// The `caller` object of the endpoint's entry in the profile, which the
    /// harness sends and never reads (TOOL-39).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller: Option<Map<String, Value>>,
}

/// The body of a response that refuses a request of the external tools
/// protocol.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EndpointError {
    /// The class of the refusal.
    pub class: Class,
    /// What was refused, for an operator. No model is shown it.
    pub message: String,
}
