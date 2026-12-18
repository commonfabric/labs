# Gateway request provenance

A gateway can serve many workloads through the same provider credential.
The harness identifies each session to gateways configured with
`"attribution": true` in the [model configuration](../../runtime/core/harness/model/README.md#configuration).
Attribution is off by default. It belongs to the session, so sessions sharing
a process can report different values.

## Fields

[`attribution_headers()`](../../runtime/core/harness/model/src/gateway.rs)
sends each field the session supplies under its own `x-cf-harness-*` header.
The fields are `principal`, `invoker`, `session`, `service`, `agent`, `command`,
`ci` and `dispatch`. The user agent repeats them for gateways that log only
that header. It includes at most the first eight characters of the session
identifier.

Keep request content out of attribution. Prompts, tool arguments and model
responses do not belong in headers or access logs.

## Gateway configuration

The gateway names each header it handles. A Lua filter copies the names it
knows into dynamic metadata, and a patch policy removes those names from the
request; both lists are written out in the infra repository, under
`k8s/manifests/envoy-gateway/`. Neither is a prefix match. A field added to
`attribution_fields()` and not to those lists travels to the model vendor and
appears in no log, so a new field is two changes across two repositories.

The gateway requires the invoker, principal and session headers on every
request to its LLM hostname. It returns HTTP 400 before forwarding upstream
when any of the three is absent or empty. Browser CORS preflights do not
require provenance.
