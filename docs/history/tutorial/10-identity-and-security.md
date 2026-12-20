---
status: historical
created: 2026-06-12
archived: 2026-12-19
reason: "Superseded by the compiled row runtime and its authoring tools."
---

# Chapter 10 — Identity, Authorization, and Isolation

Two trust problems run through everything so far. *Who* is writing to a
space — across browsers, CLIs, and servers, with no accounts database
anywhere in the design? And how can the platform run *user-authored
programs* against real user data? This chapter covers both: cryptographic
identity, session authorization, and the layered sandboxing of pattern
code. Code: `base/identity`, the auth hooks in `runtime/toolshed` and
`runtime/memory`, and `base/iframe-sandbox`.

## Identity: keypairs all the way down

There are no usernames or server-side accounts. Every identity is named by a
DID (`base/identity/src/identity.ts`). An ML-DSA-65 principal is a 32-byte
ML-DSA-65 seed, from which its ML-DSA-65 key derives, and is named by a hash of
that key, `did:peer:3zQm...`. An Ed25519 principal, the kind every identity
was before ML-DSA-65 keys, is a 32-byte Ed25519 seed, the private key of its
Ed25519 key, and is named by that key, `did:key:z6Mk...`. It may also hold an
ML-DSA-65 seed of its own and bind that seed's key, and from step 2 of the
rollout it then signs with it. Everything that acts or is acted upon — users,
services, spaces — is a DID.
[`docs/specs/hybrid-identity.md`](../../specs/hybrid-identity.md) specifies both.

Two derivation tricks recur:

- **Passphrase derivation.** `Identity.fromPassphrase(s)` hashes a string
  into a seed deterministically.
- **Hierarchical derivation.** `identity.deriveChild(name)` deterministically
  derives a child identity from a parent's ML-DSA-65 seed and a label, so it
  needs a parent that holds one.

A user's **Home space** has the user's own DID. Every other space gets its
DID from a fresh random key when it is created (see the ACL section below), so
no string recomputes it, and it is reached by its DID. A **legacy** space, one
created under the earlier naming scheme, has the DID that the earlier
derivation (`identity.legacyDerivedDid(name)`) gives its name under a
well-known passphrase. `legacySpaceDid(name)`
(`base/identity/src/legacy-space.ts`) resolves such a name to that DID,
offline and with no registry, which is why two setups agree on what
`did:key:...` a legacy space name means. It returns the DID and never the key,
and the DID names a space only if one was created there. Passphrase derivation
also defines the **shared dev identity** `cf id derive "implicit trust"` — the
DID the local toolshed itself runs as in dev mode. Because it comes from a
public string, *everyone* who derives it gets the identical keypair. That is a
convenience on your own localhost (CLI, browser, and server can all act as one
admin identity) and a footgun anywhere shared: derive or browser-import it
against a server other people use and you all become the *same* principal —
seeing and overwriting each other's `PerUser` data. Use a unique `id new` key
for your own identity; reserve `implicit trust` for deliberately acting as a
local dev server's operator. See `docs/features/shared-identity.md`.

## Passkeys: the browser login

The shell never asks for a password and never stores a private key on a
server. Login (`base/identity/src/pass-key.ts`):

1. `navigator.credentials.create()` makes a WebAuthn **passkey** (resident
   key, e.g. in iCloud Keychain or a security key), requesting the **PRF
   extension**.
2. The PRF extension lets the authenticator evaluate a pseudo-random
   function; its 32-byte output becomes the seed of the user's root
   identity (`Identity.fromRaw(seed)`).
3. The root identity is cached in IndexedDB (`common-key-store`) for the
   session; its DID is also the DID of the user's Home space.

So the user's "account" is reconstructible from their passkey alone, on any
device, with the actual signing key never leaving the authenticator's
control path. The CLI does the equivalent with a key file (`cf id derive`,
`CF_IDENTITY`).

## Authorizing the connection

How does the server know a WebSocket client may touch a space? In the
current (v2) protocol, authorization happens at **session open**
(`runtime/runner/src/storage/v2-remote-session.ts`,
`runtime/toolshed/routes/storage/memory.ts`):

1. The client receives `sessionOpen.audience` and a one-time
   `sessionOpen.challenge` from the server's `hello.ok`.
2. The client builds a `session.open` invocation and signs its hash with the
   user's key. The signed invocation includes:
   - `iss`: the user DID
   - `cmd`: `"session.open"`
   - `sub`: the space DID
   - `aud`: the server DID from `sessionOpen.audience`
   - `challenge`: the challenge value from `sessionOpen.challenge`
   - `iat` and `exp`: the signed time window
   - `args.protocol` and `args.session`: the protocol and session descriptor
3. The server verifies the signature against the issuer DID. It also verifies
   that the signed invocation matches this session-open request, the advertised
   audience, the current connection challenge, and the allowed time window.
   That prevents replay onto another server or onto a later connection.
4. The issuer becomes the session's pinned **principal**: reopening the
   session as someone else fails, a stolen stale token is revoked, and —
   importantly — the principal is what keys the `user:`/`session:` scope
   partitions from Chapter 9. `PerUser` isolation is cryptographic
   identity, enforced in the storage engine.

## Authorization: per-space ACLs

Beyond authentication, per-space **ACLs** are wired into the v2 server itself.
A space can carry an ACL document (addressed by the wire entity id
`of:<space DID>`; types in `runtime/memory/acl.ts`, managed by the runner's
`ACLManager` and surfaced as `cf acl`) granting READ/WRITE/OWNER capabilities.
A pattern's handler changes it with `grantSpaceAccess()` and
`revokeSpaceAccess()`.
The server evaluates them per message — session-open, queries, and watches need
READ; `transact` needs WRITE; writing the ACL itself needs OWNER, except that
any member may remove their own entry from a list with no `"*"` entry
(`cf acl leave`). A fresh space is read-only until its space identity (or a
configured service DID) writes a valid ACL with at least one concrete OWNER, and
that genesis is the only thing the space identity may do as the space. Creating
a space (`cf space create`, the Home pattern's Spaces tab, or
`Runtime.createSpace()`) generates a random key, uses it once to write the
genesis ACL — the creator as an OWNER, plus any grants the creator chose —
and drops it. Opening a space never creates one, except a user's Home space: it
uses the user's own identity for both roles and is born private on its first
open by claiming `{ [space]: "OWNER" }`.

As a temporary pre-launch compatibility rule, a populated space that has never
had an ACL is authenticated-public READ/WRITE but never OWNER. A malformed,
ownerless, or retracted ACL fails closed. ACL replacement must be a whole,
space-scoped document and may not remove the last concrete owner. Enforcement
is a deployment dial (`MEMORY_ACL_MODE`: `off`/`observe`/`enforce`) that
defaults to `enforce`; `enforce` additionally revokes live sessions that lose
access. Operators can still select `observe` or `off` explicitly. Structural
ACL validity and fresh-space genesis remain hard invariants in `observe` mode.

## Reading and changing a space's ACL

That genesis makes **a newly created space private to its creator.**
`cf space create` prints the new space's DID, which the commands below keep in
a shell variable; `cf acl ls` shows the space's ACL document:

```bash
SPACE=$(cf space create --identity ./my.key --api-url https://api.example.com)
cf acl ls --identity ./my.key --api-url https://api.example.com --space "$SPACE"
```

That prints a bordered `DID` / `CAPABILITY` table (or `No ACL entries found.`
if the space has no ACL yet). For the space you just created it is one row:
your own DID with `OWNER`. Grant, revoke and leave are the other three
subcommands (`runtime/cli/commands/acl.ts`):

```bash
# Grant, or change an existing grant. Capability is READ, WRITE, or OWNER.
cf acl set did:key:z6Mkk... WRITE --space "$SPACE"

# Revoke one identity — but while `*` is present this revokes nothing;
# see the caveat below.
cf acl remove did:key:z6Mkk... --space "$SPACE"

# Open the space to every authenticated identity.
cf acl set ANYONE WRITE --space "$SPACE"

# Drop the wildcard — this is what makes an open space private again.
cf acl remove ANYONE --space "$SPACE"

# Remove your own identity, giving up the access it had.
cf acl leave --space "$SPACE"
```

**A wildcard entry changes what the per-identity commands mean.** The server
resolves a principal's capability as *its own entry if it has one, otherwise
the wildcard's* (`#resolveCapability` in `runtime/memory/v2/server.ts`:
`acl[principal] ?? acl["*"]`). While `"*": "WRITE"` is in the ACL, that
fallback is WRITE, and it produces two counter-intuitive results:

- `cf acl remove <did>` **revokes nothing.** It deletes that identity's
  explicit entry, which drops them onto the wildcard's WRITE. `cf acl ls` will
  stop listing them and they will keep writing.
- `cf acl set <did> READ` is a **downgrade, not a grant.** An explicit entry
  shadows the wildcard, so a principal who had WRITE via `*` ends up with only
  READ. (`cf acl set <did> WRITE` changes nothing today, but is a durable grant
  that survives removing the wildcard.)

A legacy named space carries `"*": "WRITE"` in its genesis document, so `cf acl
ls --space my-space` on one prints two rows: its owner with `OWNER`, and `*`
with `WRITE`. To make one private, run `cf acl remove ANYONE` first, then grant
each identity what it should have. Until the wildcard is gone, treat the space
as world-writable regardless of what the per-identity rows say.

`--identity`, `--api-url` and `--space` fall back to `CF_IDENTITY`,
`CF_API_URL` and `CF_SPACE`. `--space` takes a DID, or a legacy space name that
resolves to one. `ANYONE`
is the CLI spelling of the `"*"` wildcard, so the shell does not glob-expand it
before the CLI sees it — `cf acl ls` still prints the raw `*`.

All four commands act as the identity in the key file, and writing the ACL needs
OWNER, so you can only administer a space you own. Leaving is the exception: any
member may remove their own entry, whatever its level, and nothing else.
`cf acl leave` refuses, saying why, a space whose ACL has a `*` entry, since
that entry would still admit you, and a space you are the last concrete OWNER
of; make someone else OWNER first. Once you have left, a server in `enforce`
mode ends your session there, and you can no longer read the space; in `observe`
and `off` modes it ends no session for a lost entry, and does not stop the reads
those modes allow. Two guardrails come from the server rather than the CLI: it
refuses any mutation that would leave the space with no concrete (non-`"*"`)
OWNER, so this is not a way to lock yourself out; and it requires an ACL change
to arrive as a single whole-document replacement, which is why `ACLManager`
writes the entire ACL on every grant. That rule and the genesis rule are
catalogued as INV-12 and INV-13 in
[`docs/history/specs/memory-v2/09-invariants.md`](../specs/memory-v2/09-invariants.md).

## Running untrusted code: three rings

Patterns are arbitrary user (often LLM-written) code operating on private
data. The containment is layered:

**Ring 1 — the compiler (Chapter 7).** Validation stages reject hostile or
unworkable constructs; emitted module-scope functions are frozen; every
handler/lift carries a schema that *declares* what it reads and writes. The
schema is a capability manifest: the runtime passes a handler exactly the
cells its context schema names — with write handles only where the schema
says `asCell` — rather than ambient access to the space.

**Ring 2 — SES.** Compiled pattern code executes inside SES (Secure
ECMAScript) compartments: hardened intrinsics, no ambient authority.
Nondeterminism and timing channels are denied at the platform layer, so the
ambient clock and entropy intrinsics — `Date.now()`, no-argument
`new Date()`, and `Math.random()` — are gated rather than freely available.
Inside a handler the runtime allows them (the clock coarsened to one-second
resolution, entropy passed through); in a `lift`/`computed` or at pattern-body
level they throw a `TimeCapabilityError`. Authored code calls these built-ins
directly; the former `safeDateNow()`/`nonPrivateRandom()` helpers that used to
wrap them are now removed. To read a live clock reactively in a computed, use
the `#now` wish. `fetch()` follows the same rule: it works only inside a
handler (elsewhere it throws), and its completion is coarsened to one-second
resolution so a network round trip cannot serve as a fine clock.

**Ring 3 — the iframe sandbox.** For fully untrusted rendered content,
`base/iframe-sandbox` adds a process-level browser boundary with a
clever double-iframe construction: an **outer** iframe loaded via `srcdoc`
carries a strict Content-Security-Policy meta tag
(`default-src 'none'`, no form posts, no child frames, connections limited
to the host); per the CSP spec, a nested `srcdoc` document *must inherit*
those policies — so the **inner** iframe, which holds the guest code,
cannot shed them. The guest gets no direct data access at all: reads,
writes, and subscriptions cross the boundary as a postMessage IPC protocol
mediated by the host (`src/ipc.ts`), which applies policy per request. The
package README is candid that exfiltration hardening (e.g. covert channels
via permitted fetches) is ongoing work.

**Beyond the rings — Contextual Flow Control (CFC).** The rings bound what
untrusted code *can do*; CFC (`runtime/runner/src/cfc/`) tracks what data
it *touched*. Every value can carry a label: **integrity atoms** recording
who or what vouches for it (`PolicyCertified`, `InjectionSafe`,
`LlmDerived`, `ExternalIngest`, ...) and **confidentiality clauses**
(conjunctive normal form, including author-written disjunctions) saying who
may observe it. The runtime derives a conservative flow join per
transaction — LLM output is stamped `LlmDerived` at the store boundary;
data arriving over vouched channels (OAuth, the ingest endpoint of
Chapter 11) gets a runtime-minted, unforgeable `ExternalIngest` provenance
mark — and can refuse operations that would launder a label or fall below a
required-integrity floor (e.g. tool inputs that demand certified data).
Deployments dial it along four independent axes — enforcement mode
(`disabled`/`observe`/`enforce-explicit`/`enforce-strict`), flow-label
persistence (`off`/`observe`/`persist`), the write floor, and trigger-read
gating; the shell today runs `enforce-strict` with flow labels at
`persist`. The verified-source `$implRef` machinery (Chapter 7) is what
ties labels to the exact code that produced a value. Specs live in
`docs/specs/cfc-*.md`; demo patterns in `patterns/cfc-*`.

The rings compose with the data layer: even code that breaks ergonomics
rules still acts *as* its session's principal, inside one space's replica,
through schema-bounded handles, with every commit journaled in the
append-only history of Chapter 9 — and, with CFC, with the provenance of
what it read and wrote labeled. Damage is scoped and auditable by
construction.

---

**Next:** [Chapter 11 — The deployed system](11-deployed-system.md): all
the layers assembled into the thing users actually run.
