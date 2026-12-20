---
status: historical
created: 2026-02-26
archived: 2026-12-14
reason: "Superseded by the compiled row runtime at cutover."
superseded-by: docs/specs/compiled-row-runtime/10-effects-and-agents.md
---

# Webhook Ingress System

## Status

Draft — seeking framework author review

## Overview

The webhook ingress system allows external services (GitHub, Stripe, Slack, etc.) to push data into Common Fabric patterns via standard HTTP webhooks. Each webhook is a stable HTTPS endpoint that accepts JSON payloads authenticated with a bearer token and sends them into a reactive stream.

This is a generalization of the OAuth callback flow: any external service that can POST to a URL can inject data into the reactive cell graph. Patterns subscribe to the inbox stream and react to new payloads automatically.

## Trust Model

Secrets (the webhook URL and bearer token) flow through the system without patterns needing to read them directly:

1. A pattern creates an inbox stream and a **confidential config cell** (CFC-labeled)
2. The pattern renders `<cf-webhook>`, which calls `POST /api/webhooks` with both cell links, in a request the runtime signs as the user
3. Toolshed generates the ID and secret, stores the registration in its own service space, and writes `{ url, secret }` into the confidential config cell
4. The pattern binds the confidential config cell to `<cf-secret-viewer>` components
5. The user clicks "Reveal" in the trusted UI component to see and copy the values
6. The pattern code never reads the URL or secret directly

This approach means even a compromised or malicious pattern cannot exfiltrate webhook secrets — they exist only in CFC-labeled cells displayed by trusted system components.

**Exception:** A Webhook Manager pattern (trusted-by-policy) may read the confidential config cell directly for administrative purposes.

## Data Flow

```
Pattern                     Toolshed                    External Service
  │                           │                              │
  ├─ Creates inbox stream     │                              │
  ├─ Creates config cell      │                              │
  │  (CFC "confidential")    │                              │
  │                           │                              │
  ├─ POST /api/webhooks ─────►│                              │
  │  { cellLink,              │                              │
  │    confidentialCellLink } │                              │
  │                           ├─ Generate ID + secret        │
  │                           ├─ Store registration in       │
  │                           │  service space               │
  │                           ├─ Write URL+secret to         │
  │                           │  config cell                 │
  │◄── { id, name } ─────────┤                              │
  │                           │                              │
  ├─ Bind config cell to      │                              │
  │  <cf-secret-viewer>       │                              │
  │                           │                              │
  │  User copies URL+token    │                              │
  │  from cf-secret-viewer    │                              │
  │  and configures external  │         ┌─────────────────── │
  │  service                  │         │                    │
  │                           │         ▼                    │
  │                           │◄─ POST /api/webhooks/:id ───┤
  │                           │   Authorization: Bearer ...  │
  │                           │   { payload }                │
  │                           │                              │
  │                           ├─ Verify bearer token         │
  │                           ├─ Send payload to inbox stream│
  │                           │                              │
  ├─ Reactively observes      │                              │
  │  inbox stream event       │                              │
```

## Storage Architecture

All state lives in cells — no in-memory indexes, no server-side registries that are lost on restart.

### Per-webhook registration cell

Stored in **toolshed's service space** (`identity.did()`):
- Entity: `of:${sha256("cf:webhook:" + webhookId)}`
- Contains: `{ id, secretHash, cellLink, enabled, name, createdBy, creator, createdAt }`, where `createdBy` is the space the webhook delivers to and `creator` the verified DID that made it
- Any of the 21 toolshed instances can read this via shared storage

### Confidential config cell

Stored in **user's space** (pattern-created, CFC-labeled):
- Written once by toolshed at creation time
- Contains: `{ url, secret }`
- Displayed to user via `<cf-secret-viewer>`

### Inbox stream

Stored in **user's space** (pattern-created):
- Each webhook delivery calls `.send(payload)` on the stream
- Patterns that want to accumulate payloads handle that themselves via a handler

### Per-space webhook index

Stored in **toolshed's service space**:
- Entity: `of:${sha256("cf:webhooks-for:" + space)}`
- Contains: `string[]` of webhook IDs belonging to that space
- Used by the admin list endpoint; patterns should not depend on this

### Discovery

Patterns that create webhooks export their webhook metadata as output properties, discoverable via the wish/summary-index mechanism. This is the idiomatic Common Fabric approach — no server-side registry array needed for pattern-level discovery.

## API Reference

### `POST /api/webhooks` — Create webhook

Called by the `cf-webhook` component to register a new webhook. The request carries a first-party request proof (`docs/specs/toolshed-access-control.md`), which the runtime client adds for a component and the fetch builtins do not add for a pattern. The signer must be able to write the space of each cell link.

**Request body:**
```json
{
  "name": "GitHub Push Events",
  "cellLink": "<serialized inbox cell link>",
  "confidentialCellLink": "<serialized config cell link>"
}
```

**Response (200):**
```json
{
  "id": "wh_abc123...",
  "name": "GitHub Push Events"
}
```

The URL and secret are NOT returned in the HTTP response. They are written to the confidential config cell.

**Response (401):** No valid request proof

**Response (403):** The signer may not write a space a cell link names, or the confidential config cell links out of its space

### `POST /api/webhooks/:id` — Ingest payload

Called by external services to deliver webhook payloads.

**Headers:** `Authorization: Bearer whsec_...`

**Request body:** Any valid JSON

**Response (200):** `{ "received": true }`

**Response (400):** Invalid JSON payload

**Response (401):** `{ "error": "Invalid request" }` — uniform for missing webhook, disabled webhook, wrong token

**Response (403):** The webhook's creator may no longer write its space, or the webhook names no creator, as every webhook made before registrations recorded one does; delete it and create it again

**Response (502):** Downstream write failed (retry safe), or the inbox links out of its space

### `GET /api/webhooks?space=...` — List webhooks

Admin endpoint. The request carries a first-party request proof, and the signer must be able to write `space`.

**Response (200):**
```json
{
  "webhooks": [
    {
      "id": "wh_abc123...",
      "name": "GitHub Push Events",
      "cellLink": "...",
      "enabled": true,
      "createdAt": "2026-02-23T...",
      "createdBy": "did:key:..."
    }
  ]
}
```

`secretHash` is stripped from the response.

**Response (401):** No valid request proof

**Response (403):** The signer may not write `space`

### `DELETE /api/webhooks/:id` — Delete webhook

Removes a webhook registration. Called by the `cf-webhook` component, with a first-party request proof. The signer must be able to write the space the webhook delivers to (`createdBy`).

**Response (200):** `{ "deleted": true }`

**Response (401):** No valid request proof

**Response (404):** No such webhook, or one in a space the signer may not write

**Response (500):** Failed to delete webhook

## Security Properties

### Bearer token hashing
Secrets are hashed with SHA-256 before storage. The plaintext secret is written to the confidential config cell and never stored server-side.

### Timing-safe verification
Token comparison uses constant-time byte comparison to prevent timing attacks.

### Uniform 401 responses
The ingest endpoint returns the same `{ "error": "Invalid request" }` for missing webhooks, disabled webhooks, and wrong tokens. When a webhook is not found, the token is hashed against a dummy value to prevent timing oracles.

### Body limit
A 1MB body limit is enforced on all webhook routes (create and ingest) via Hono middleware.

### CFC confidentiality labels
The config cell is CFC-labeled as confidential by the pattern that creates it. This prevents untrusted code from reading the secret.

### CORS
Delivery has permissive CORS (`origin: *`), so a sender in a browser can deliver. Create, list, and delete allow no cross-origin requests, since a proof from any key is valid: a preflight to `/api/webhooks` is refused, and the preflight for a delete, which shares its path with delivery, allows `POST` alone.

### Writes stay in the named space
Toolshed writes the confidential config cell, and sends to the inbox, with its own authority. A cell can hold links, in its value or in fields of it, that a write follows into another space, which the signer may not write. Each write checks, in its own transaction, that it lands in the space its cell link names, and writes nothing otherwise. Both check every space their transaction writes. The send also checks where the inbox's links resolve, which is where a queued event goes.

### Deliveries follow the creator's grant
The registration records the verified DID that created the webhook. Each delivery checks that it may still write the space the webhook delivers to, so removing someone's grant stops the webhooks they made.

### Scoped writes
Each webhook writes to exactly one stream. A compromised bearer token can only affect that single stream.

## `cf-secret-viewer` Component

A trusted UI component for displaying confidential strings.

### Default state
Shows greeked text: `••••••••••••hJ9k` (last 4 characters visible)

### Interactions
- **Reveal button**: Toggles between masked and full display
- **Copy button**: Copies full value regardless of reveal state
- **Auto-hide**: Reverts to masked state after 30 seconds

### Properties
| Property | Type | Default | Description |
|----------|------|---------|-------------|
| `value` | `string` | `""` | The secret string |
| `label` | `string` | `""` | Label displayed above the value |
| `trailing-chars` | `number` | `4` | Visible characters at end when masked |

### Usage
```tsx
// Shown for illustration only.
<cf-secret-viewer
  label="Webhook URL"
  value={config.url}
  trailingChars={4}
/>
<cf-secret-viewer
  label="Bearer Token"
  value={config.secret}
  trailingChars={4}
/>
```

## Multi-Instance Behavior

Toolshed runs across 21 instances behind a load balancer. The webhook system has no in-memory state — all data lives in cells via shared storage. Any instance can:

- Create webhooks (writes to service space)
- Ingest payloads (reads registration from service space, sends to user stream)
- List or delete webhooks (reads from service space)

No coordination between instances is required.

## Future Work

- **Webhook provider system pattern**: A pattern that acts as a webhook management UI, using the admin list endpoint as a backstop
- **Webhook manager pattern**: Trusted pattern for bulk webhook administration
- **HMAC signature verification**: Support HMAC-SHA256 verification for providers that sign payloads (GitHub, Stripe)
- **Per-instance LRU cache**: For high-throughput scenarios, cache hot webhook registrations in memory with a short TTL
- **Webhook delivery retries**: Queue failed deliveries for retry with exponential backoff
- **Rate limiting**: Per-webhook and per-space rate limits on the ingest endpoint
