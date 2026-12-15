# Toolshed Access Control

## Current Model

Toolshed has public routes, browser shell routes, storage routes, external
callback routes, and local privileged HTTP routes.

This document covers local privileged HTTP routes. These routes let a caller use
server-held authority. That authority may be provider API keys, local runtime
authority, toolshed service storage, or a sandbox command runner.

First-party local callers authenticate with the same user DID key that the shell
and runtime use for the logged-in user. The caller attaches a request proof. The
server verifies the proof before it starts privileged work. The verified DID is
stored on the Hono context as `verifiedUserDid` so handlers can log it and use it
for later moderation and audit work.

## Protected Now

These routes require a first-party HTTP request proof:

- `POST /api/agent-tools/web-search`
- `POST /api/agent-tools/web-read`
- `POST /api/sandbox/exec`
- `GET /api/ai/img` and `POST /api/ai/img`
- `POST /api/ai/llm` and `POST /api/ai/llm/generateObject`
- `POST /api/ai/voice/transcribe`
- `GET /api/link-preview/:url`
- `POST /api/integrations/:provider-oauth/{login,refresh,logout}`
- `POST /api/spaces/:space/ingest-channels/{mint,list,rotate,revoke}`
- `POST /api/ingest-channels/list`
- `POST /api/webhooks`, `GET /api/webhooks`, and `DELETE /api/webhooks/:id`

Every route here but the ingest-channel ones spends server-held or local runtime
authority. `web-search` uses the AI gateway. `web-read` and `link-preview` use
the Jina key. `ai/img` and `ai/voice` use the fal.ai key. `ai/llm` uses the
model providers' keys or the AI gateway. `sandbox/exec` uses the sandbox service
to run commands. Patterns call the model routes through the LLM builtins. They
call the rest, except the ingest-channel, OAuth, and webhook routes, through the
fetch builtins.
`cf-voice-input` and `cf-link-preview` call `ai/voice` and `link-preview` through
the runtime client.

`GET /api/ai/llm/models` lists the models a deployment serves. It spends
nothing, so it takes no proof, and it allows requests from any origin.

A browser loading an image sends no proof headers, so an `<img>` or a CSS
background cannot use `ai/img` or `link-preview`. A pattern shows a generated
image by passing the bytes `fetchBinary` returns to `cf-image`. Responses of
`ai/img` are marked `private`, so a shared cache does not serve them to a caller
without a proof.

The OAuth routes spend the providers' client secrets and read and write an auth
cell the caller names, with the server's own authority. So login, refresh, and
logout also authorize the caller: the verified DID must be able to write the
space the link names, by the same check pattern-lifecycle verbs make
(`authorizeSpaceWriter()` in `runtime/toolshed/lib/space-authority.ts`). The
routes then follow the links along the way to the auth cell, require the same
of the space the links lead to, and work on the cell there. The server's own
operator and service DIDs are refused, since that check admits the service DIDs
to every space, so a pattern the server runs cannot use these routes. The fetch
builtins do not sign them, so a pattern reaches them only through `cf-oauth`,
when the user acts on it. Refresh takes
the auth cell, not a token. It reads the refresh token from the stored document
of the cell the links lead to, following no link in it, and writes the new
tokens into the cell.
`cf-oauth` sends its login request through `RuntimeClient.fetchToolshed()`.

The login hands the callback an OAuth `state` that is encrypted and
authenticated with a key derived from the toolshed's identity
(`oauth2-state.ts` beside the OAuth handlers). The state names the auth cell,
the PKCE verifier, the verified DID, a random value, and an expiry fifteen
minutes after the login. Nobody without the key can read it or write one, and a
state sealed for one provider does not open at another's callback. The login
also sets the random value as an HttpOnly cookie on the callback's path. The
callback is called by the user's browser, so it carries no proof. Instead it
requires the cookie to match the state, so a provider URL that one user started
and another opens writes nothing. Once it has opened the state, the callback
deletes the cookie, whatever the outcome. It then authorizes the DID in the
state again before exchanging the code.

The write itself (`durableEdit()` in `runtime/toolshed/lib/custody-ingest.ts`)
throws when a link stored in a field of the cell redirects part of it into a
space other than the cell's. With the checks above, a caller authorized for one
space cannot make the server write to, or spend a token from, another space by
storing a link. The writes of `custodyIngest` go through `durableEdit()` too,
and are refused the same way.

The ingest-channel control plane is different in kind, and is the first route
family to close the authorization half of the gap described below. It does not
merely authenticate the caller: it takes the verified DID and requires an
explicit `OWNER` grant for it in the target space's ACL document before minting
anything (`runtime/toolshed/lib/space-authority.ts`). It is called by `cf
ingest`, not by a fetch builtin, so its paths are deliberately **not** in
`PROTECTED_TOOLSHED_FIRST_PARTY_ROUTES` — adding them would let any pattern mint
a channel with the user's authority and read the one-time token back, which
needs the `cf-secret-viewer` treatment webhooks use. Every verb is POST so
that remains possible later. See
`docs/features/self-serve-ingest-channels.md`.

The webhook routes authorize the same way, with a write grant rather than an
`OWNER` grant. The verified DID must hold a write grant
(`authorizeSpaceWriter()`) on the space a request concerns: the space of each
cell a create names, the space a list names, or the space a deleted webhook
delivers to. A webhook writes only what its creator may write: each delivery
checks the creator's grant again, and refuses a webhook that names no creator,
as every webhook made before registrations recorded one does; its owner creates
it again. The server's own principals, which the memory server lets write every
space, are refused, since a webhook is made for a person. Creating a webhook
writes its URL and secret into one cell the request names, and each delivery
sends to another, with the server's authority. A replayed create returns no
secret, since the secret goes only to the cell. A cell in a space the caller may
write can hold a link into a space the caller may not, and a write follows such
links. So each write checks, inside its own transaction, that it lands in the
space its cell link names, and writes nothing otherwise. The `cf-webhook`
component calls create and delete through `RuntimeClient.fetchToolshed()`, whose
worker signs them. The fetch builtins do not sign them, so a pattern creates or
deletes a webhook only through that component, when the user presses its button.

The protected routes do not expose wildcard CORS. Same-origin shell calls do not
need CORS. Cross-origin callers must not get a credentialed wildcard surface for
these routes. Since a proof from any key is valid, refusing cross-origin requests
is what stops a web page from making a key and signing its own. It also means
that a page whose origin is not the toolshed's, such as an embedded host, cannot
use them. The model routes make one exception: they admit a signed request from
a page whose origin is on the caller's loopback interface (`localhost` or a
loopback address, on any port), such as a local Loom page or a local
development shell calling a toolshed on another port. A remote website cannot
claim a loopback origin, but the exception trusts every service the caller runs
on loopback: script that runs on any of them can make model calls.
`runtime/toolshed/routes/first-party-routes.test.ts` checks the refusal and the
exception on the whole app.

Refusing other origins does not stop a page on a domain that resolves to the
toolshed's address. A site can make its domain name resolve to the address a
toolshed listens on, such as `127.0.0.1` for a local development toolshed. This
is called DNS rebinding. The site's page then sends the toolshed requests that
are same-origin for the browser, so no CORS check applies. Those requests carry
the site's host in their `Host` header, and proofs signed with a key the page
generated. Certificate validation stops this for a toolshed reached over HTTPS,
but not for one reached over plain HTTP. So the toolshed refuses a request to a
protected route unless the host it names is one the toolshed is reached at:

- the host of `API_URL`, the public origin;
- the host of `API_INTERNAL_URL`, the listener the server's own runtimes send
  their requests to;
- the host of `SANDBOX_TOOLSHED_URL`, the origin sandboxes call it at;
- `localhost`, or an IP address.

No site can make `localhost` or an IP address resolve to another address. So a
page's same-origin requests name `localhost` or an IP address only if the page
was loaded from that address. Only the host name is compared, not the port. The
attack needs a name the site controls, and none of the names above is one. A
deployment that answers to another name sets `API_URL` to it. A reverse proxy in
front of a toolshed reached over plain HTTP must pass the client's `Host` header
on unchanged. A proxy that replaces it with the address it forwards to makes
every request name that address, which the check admits.

A proof may name the authority the request was sent to, or the authority of any
of those three origins. The server's own runtimes sign for the public origin,
and `API_INTERNAL_URL` sends their requests to the server's own listener. The
space invitation and meeting room routes are different: they allow requests
from any origin, and their proofs must name the public origin whatever host the
request names.

## Request Proof Format

The implementation uses a CommonFabric-specific first-party request proof. It
does not use the RFC 9421 header names or vocabulary. This keeps the local
format separate from a future RFC 9421 implementation.

The custom headers are:

- `CF-Request-Auth`
- `CF-Request-Proof`
- `CF-Request-Body-SHA256`, when the request has a body
- `CF-User-DID`

The request proof covers:

- HTTP method
- HTTP authority
- Path, including the query string
- `CF-Request-Body-SHA256`, when the request has a body
- `CF-User-DID`
- Issue time, valid-until time, proof DID, and proof kind

The `CF-Request-Auth` header includes `issued-at`, `valid-until`, `proof-did`,
and `proof-kind`, which is `ed25519` for a bare Ed25519 signature and
`mldsa65` for a principal signature made with an ML-DSA-65 key
([`hybrid-identity.md`](hybrid-identity.md)), and must name the kind the proof
is. The `proof-did` value is the verified principal DID. The
`CF-User-DID` header must match that key and is covered by the proof.
`CF-Request-Proof` and `CF-Request-Body-SHA256` use unpadded base64url values.

Requests expire quickly. The verifier rejects expired proofs, proofs issued too
far in the future, and proofs with an excessive lifetime.

## First-Party Caller Behavior

The LLM builtins sign every model call with the runtime's key
(`Runtime.llmCallOptionsFor()`), for the endpoint the runtime resolves for the
calling space: the space's host, or the runtime's deployment. A pattern supplies
the model request but not the URL. `cf pattern publish` signs its model call
with the person's identity. Another caller of `@commonfabric/llm` passes a
signer with each call, or its calls are refused.

For the fetch builtins and the runtime client, the runtime adds request proofs
only to narrow requests. For a fetch builtin:

- the resolved URL must target the runtime API origin
- the method and path must be those of one of the protected local routes,
  other than the model routes, which the LLM builtins sign instead

A UI component has no key. It calls `RuntimeClient.fetchToolshed()`, and the
worker that holds the key signs and sends the request, under the same two
conditions, except that the route may also be one that only a component may
call: an OAuth login, refresh, or logout, or creating or deleting a webhook.

The runtime replaces caller-supplied proof headers for protected routes. It does
not add user request proofs to arbitrary external requests, even when the path
looks like a toolshed route.

## Routes Verified Elsewhere

Memory WebSocket `session.open` is privileged but not in the protected set
above: it has its own DID-key verification path.

## Remaining Gaps

- There is no replay cache, so the request proof does not prevent replay
  of captured HTTP messages. Toolshed expects TLS to keep an attacker from
  observing and replaying a request on the wire. If a complete valid request is
  obtained some other way, it can be replayed until the proof expires. Short
  expiration and method, authority, path, query, DID, and body binding limit
  where that captured request can be used. A route whose response MINTS a
  credential needs more than that, because a replay would hand the replayer a
  live token that outlives the proof window: the ingest-channel `mint` and
  `rotate` verbs therefore take a caller-supplied `requestId`, persisted beside the
  registration, and answer a repeat with 409 and no secret. Any future
  credential-minting route needs the same treatment.
- A verified proof proves control of the DID key. It does not prove that the
  caller is code shipped by the shell. Toolshed does not yet have a server-side
  logged-in user registry or DID allowlist for these local HTTP routes.
- To find the auth cell, the OAuth routes follow its links with the server's
  authority, reading each document on the way whatever its space. Only the
  cell the links lead to is then read or written, and only when the caller may
  write its space. Whether a route admits a link therefore tells the caller
  where links stored in another space lead.
- Authentication identifies the caller. For most routes it still does not
  authorize which user DID may operate on which sandbox or service record.
  The ingest-channel control plane, the OAuth routes, and the webhook routes
  are the exceptions, and the pattern to copy: they resolve authorization
  against the space ACL document, so their strength is inherited from the
  memory layer rather than asserted locally, and tightens automatically as the
  ACL model tightens.
- This does not add new URL allowlists or destination filtering. Existing SSRF
  defenses stay in their current route handlers.

## Attack Vectors Covered

- A caller without a valid proof cannot start protected privileged work.
- A proof cannot be reused across another protected route because the path is
  covered by the proof.
- A proof cannot be reused across another host because the authority is covered
  by the proof.
- A web page whose domain name resolves to the toolshed's address cannot call a
  protected route, because the toolshed refuses a request naming a host it is
  not reached at.
- A body cannot be changed after the proof is attached because
  `CF-Request-Body-SHA256` is verified and covered by the proof when a body is
  present.
- A caller-supplied user DID header is not trusted unless it is covered by a
  valid proof from the same DID key.
