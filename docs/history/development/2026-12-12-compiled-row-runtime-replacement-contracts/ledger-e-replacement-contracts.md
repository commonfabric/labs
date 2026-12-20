---
status: historical
created: 2026-12-12
archived: 2026-12-12
reason: "Gap analysis of 2026-12-12 between the compiled row runtime specification and what a complete replacement of the existing runtime needs, read from seven exported snapshots of six repositories; kept as the evidence the specification's failure tables cite as E-NNN."
---

# Ledger E: gaps between the compiled row runtime specification and a complete replacement of the existing runtime

Subject: the specification under `docs/specs/compiled-row-runtime/` as
extended for replacing the existing runtime. The extension is modules 17 to
24 and the "Administration" section of module 13. Each entry below is one
thing the runtime being replaced does, or one thing the implementation of
the specification does, that modules 00 to 16 did not cover.

This ledger continues the numbering scheme of
[the lessons record](../2026-12-09-compiled-relational-runtime-prototype/lessons.md),
its ledgers A, B, and C, and
[ledger D](../2026-12-10-compiled-row-runtime-specification-review/ledger-d-specification-review.md).
Entry numbers are grouped by area, and the numbers between groups are not
used: E-001 to E-009 connection, E-021 to E-027 addresses, E-031 to E-035
invocation, E-041 to E-045 interface and reads, E-051 to E-057 spaces,
E-061 to E-066 identity, E-071 to E-078 sharing, E-081 to E-084 lifecycle,
E-091 to E-099 surfaces. E-007 and E-092 are not used.

## Sources

Seven snapshots were read, each a plain export with no version history:

- `commonfabric/labs` main at `e27f6979f3` (runtime, base, docs, tasks, and
  skills). A citation with no prefix is a path in this snapshot.
- The implementation head: pull request #10529, branch `compiled-row/v2`,
  at `5419ce59cf`. Cited as "implementation head".
- Loom, which holds the Common Fabric Service (CFS), at `86eab234fa`. Cited
  as "Loom".
- The native Weaver at `997cfb72f`. Cited as "Weaver".
- Web Weaver at `0abbcbf`.
- infra at `c12fa978`.
- `commonfabric/specs` at `bafdbbf7`, the Contextual Flow Control (CFC)
  specification. Cited as "CFC specification" with a section or a path
  under `cfc/`.

Nothing was run: no server, no test, and no build. Every claim comes from
reading code and documents. Where a claim was followed through code and its
result was not observed, the entry says "traced". Nine research reports, one
per subject, hold the full citations, and an entry names one ("labs-tools
report") where it gives a section in place of a path.

## Summary by area

| Area | What exists in the runtime being replaced | What the specification said before this extension | The gap | Where it is now specified |
| --- | --- | --- | --- | --- |
| Connection and compatibility | A handshake that names a protocol and exchanges more than forty capability flags, of which one must match; two hard refusals that tell a client to update; client retirement disabled; sessions kept in process memory; signed HTTP requests beside the socket | SERVER-8 to SERVER-19: one WebSocket on TLS, a session authenticated by a signature, a bounded outbound buffer, and a resume from the last applied position. The message table of module 09 had no opening or version message, and SERVER-44 covered only the database format | No description of a server, no exchange of features, no proof by the server, and no rule for retiring a client, for a restored store, or for the files of a build | Module 17, CONN-1 to CONN-22 |
| Addresses | One reference parser and renderer with a CI gate over documented examples, at least six other readers, no place for a server, and names that resolve by a public derivation | LIFE-52 required a tool's addresses to be accepted by "the repository's reference parser". CLIENT-18 let a client name a row only by an identifier the server sent. No grammar was given | No grammar, no authority, no text form for a space, an instance, or an export, and no message that resolves an address | Module 18, ADDR-1 to ADDR-21 |
| Interface and reads | Tools build a whole client runtime and read documents themselves; the wire offers graph queries, an identifier listing, and watch sets; the agent harness has a fixed table of tools; listings come from the root pattern's registry | PLAN-51 and PLAN-52 put the interface in the plan. `subscribe` and `window` read exported views. EFFECT-46 said a tool that reads evaluates a view | No message that describes an instance, no read that is done once, no rule for what a client without a core is sent, and no rule for what a listing or a position discloses | Module 19, READ-1 to READ-18 |
| Invocation and outcomes | A verb call with an event identifier and a create-only receipt; the phases dispatched, committed, readback, and settled; a `withheld` result; many writes by tools that are not events | The `event` message and five outcomes in module 09, SERVER-10 and SERVER-11, the retry window of STORE-65, and CLIENT-44 to CLIENT-47 | No result value in an outcome, no message that finds an outcome again, no rule for what a sender is shown, no rule for delivery after access changed, and no statement that a commit is not a completed effect | Module 20, CALL-1 to CALL-27 |
| Spaces and membership | A genesis commit signed by the client; one access-control document per space with the levels read, write, and owner and an entry for everyone; service principals that own every space; deletion by a tombstone | "The space's owner" was used in the data model, in the upgrade rule LIFE-59, and in the recovery rule LIFE-24 with no definition. Module 11 had a directory of spaces. Nothing created a space or held its members | No creation message, no member relation, no definition of an owner, and no rule for several owners, the last owner, removal, or deletion | Module 21, SPACE-1 to SPACE-25 |
| Identity and delegation | One Ed25519 key per person, copied to every device and every agent runner; a root delegation per profile with no expiry; proof chains checked when a session opens; no agent principal | SERVER-13 to SERVER-15: a signature over a challenge, one acting principal per session, and a delegation "that the existing identity package verifies" for a session that acts for another principal. EFFECT-49 gave an agent its own principal | No kinds of principal, no parts, scope, expiry, or revocation of a delegation, no key for a device, and no bound on what a session that acts for another may do | Module 22, IDENT-1 to IDENT-22 |
| Sharing and invitations | An invitation ledger in tables beside each space's store; preview and redemption over signed HTTP or a session open; an inbox space that grants everyone write; offers made by a host in three steps; standing shares of connector data; a table of meeting rooms outside any space | Nothing. Modules 00 to 16 had no invitation, and the grants of module 08 had no message that created one | No invitation, no redemption, no way for a principal with no role to send into a space, and no rule for a product protocol that takes several steps | Module 23, SHARE-1 to SHARE-19 |
| Pattern lifecycle and administration | `setsrc` with a pin on the compiled identity; a served lifecycle request with four verbs; a history panel with a fork view and two kinds of restore; a pattern index as a separate service | LIFE-54 to LIFE-62 for saving, upgrading, and recompiling, and LIFE-49 to LIFE-53 for tools. A save carried an expected plan hash that checked only the compile | No condition on what a space runs, no request key on a save, no check that writes nothing, and no views or verbs for instances, history, and restore | Module 13, LIFE-63 to LIFE-75 |
| Surfaces | The `cf` command line, the mount, the inspector, the shell, the agent harness and runner, an embedding host contract, CFS's sidecar, two Weavers, HTTP services outside any space, and the deployment's operations | LIFE-49 to LIFE-53 named the tools in five requirements, and EFFECT-46 to EFFECT-49 named the harness | No account of what each surface needs from the contracts above, and no decision on what each keeps, changes, or drops | Module 24 (`24-surfaces.md`), the coverage matrix |

## Assumptions the brief made that the code does not bear out

The research was commissioned with a brief that described the existing
system in one paragraph. The reports returned these corrections.

- Device delegation does not exist. Every device, command line, agent
  runner, and Loom host that acts as a person holds a copy of that person's
  root private key.
- The CFC specification has no model of identity or delegation: no key
  type, no rotation, no binding of a device to a person, and no atom for one
  principal acting for another.
- The native Weaver never talks to a Labs server. Every request goes to
  CFS, and Labs code reaches it only inside web views that CFS serves.
- Most writes by tools are not events, where LIFE-49 said each is one. No
  tool is a protocol client: `cf` builds a whole runtime in its own process,
  and the agent harness links the runtime as a library.
- The implementation head has code for most of M0 to M8, while its plan
  says "not started" and its specification says "Nothing here is built".
- Loom-specific logic exists in the runtime: the Loom root pattern, the
  `loom` space kind in the meeting-room allocator, a Loom pairing client,
  and the standing-share module are in Labs main.
- There is no agent principal, where EFFECT-48 and EFFECT-49 describe one.
  The harness and the runner sign with the person's key.
- Placement is a fixed function of the last character of a space's
  identifier, not a lookup.
- A reference conveys no rights, and spaces are still open by default. A
  space other than a home is created with a write entry for everyone, and a
  direct offer grants owner by default.
- Production space stores have no automated backup, and no document that
  was read designs recovery after a server is restored.
- Web Weaver compiles patterns in the browser from source the server sends,
  with a runtime pinned to one Labs commit.

## Connection and compatibility

### E-001 Compatibility is decided by capability flags and by building both sides from one checkout, and nothing retires a client
- Found: The memory handshake sends a protocol name and boolean flags, and
  only `modernCellRep` must match (`runtime/memory/v2.ts:3500-3503`). Two
  conditions end in `clientUpdateRequired`. The server refuses any minimum
  client generation other than 0 (`runtime/memory/v2/server.ts:4689-4693`).
  Build identifiers are diagnostic, Web Weaver reports no build, and CFS
  finds capabilities by probing. The implementation head's server and
  browser core match because one script builds both (implementation head
  `runtime/row-client/scripts/build-browser.ts:189-203`).
- Answered by: CONN-3, CONN-5, CONN-7, CONN-8, CONN-17, CONN-19.

### E-002 An open tab cannot load the rest of its own build after an upgrade, and a reload can lose unconfirmed writes
- Found: A compiled server serves only its own build. The `builds/<id>/`
  prefix is an alias, so an old tab that asks for a chunk gets the new
  build's file or the page fallback
  (`runtime/toolshed/routes/shell/shell-static.ts:30-40`). On
  `clientUpdateRequired` the shell shows a card that asks for a reload and
  says some changes were not confirmed as saved (`RootView.ts:1185-1196` in
  `runtime/shell`). Nothing reloads automatically.
- Answered by: CONN-20, CONN-21.

### E-003 Session state is in process memory, a resume after a restart is accepted as new, and a store restored behind a client is not detected
- Found: The session registry is a map in the server process. After a
  restart a resume finds no record, and the server registers a new state
  with the position the client sent
  (`runtime/memory/v2/session-registry.ts:472-494`). No check found compares
  the server's log with what the client saw, and the effect on a client
  ahead of a restored server was not traced further. In the implementation
  head the server never reads the positions a subscribe sends, and the
  restore generation is not on the wire
  (implementation head `runtime/core/store/src/image/mod.rs:52-57`).
- Answered by: CONN-15, CONN-16.

### E-004 A server proves nothing to a client
- Found: A server's identity is its process key, published unsigned in
  `hello.ok` and in the deployment's meta document
  (`runtime/toolshed/routes/storage/memory.ts:85-300`). A client puts that
  identifier in the audience of what it signs and verifies no signature
  from the server. It takes the identifier from the server it is already
  talking to. Outside the router's records in routed mode, no server proves
  its identity by a signature.
- Answered by: CONN-3, CONN-9.

### E-005 Requests outside the session are signed without replay protection, and some routes take no credential
- Found: An HTTP request carries a signed proof valid for 60 to 300
  seconds, with no nonce and no record of proofs seen
  (`runtime/runner/src/toolshed-http-auth.ts`), so a captured request can be
  sent again inside its window. Blob upload and blob read take no credential
  (`runtime/toolshed/routes/blobs/blobs.index.ts:197-222`). The model,
  image, voice, and sandbox routes accept any valid key
  (`runtime/toolshed/middlewares/first-party-http-auth.ts:58-63`).
- Answered by: CONN-13.

### E-006 An address has no place for a server, and placement is a rule on the last character of the space identifier
- Found: A cell reference has no host part
  (`docs/specs/cell-reference-grammar.md:1095-1098`). The server comes from
  a command option, the page's host, the person's table of spaces in Home,
  or the deployment's meta document. Unlisted spaces are placed by the last
  base58 character of the identifier
  (`runtime/memory/v2/routed-directory.ts:1-63`), and nginx applies the same
  rule (infra `ansible/roles/nginx/templates/toolshed.conf.j2:78-151`).
- Answered by: ADDR-2, ADDR-3.

### E-008 A session that reads slowly is closed (in the implementation head), and the stock client transport never reopens
- Found: SERVER-12 says a slow session has its deltas dropped and
  continues. The implementation head closes the session when its queue of
  256 messages is full (implementation head
  `runtime/core/server/src/session.rs:139`). Its browser host can resend
  pending events on a new connection, but its transport never opens one
  (implementation head `runtime/row-client/src/host/transport.ts:29-110`).
- Answered by: CONN-18.

### E-009 A client in another language decodes values with its own decoder, and the implementation head's wire has no published vectors for other languages
- Found: The native Weaver has a Swift decoder for the Labs value model,
  checked against one conformance fixture (Weaver
  `shared/WeaverFabricBody.swift:1-50`). It checks two classes and keeps the
  others as tags. The implementation head's wire is a private binary
  protocol. The vectors the research found are in the server crate's own
  tests (implementation head `runtime/core/server/tests/protocol.rs`), and
  it reported no decoder and no vectors for another language.
- Answered by: CONN-2.

## Addresses

### E-021 A value that has the form of a link or an address is followed as a reference
- Found: In the harness, a string in a command's reply of the form
  `pattern:<space>/<piece-id>` becomes the handle for that piece
  (`runtime/cf-harness/README.md:49-62`). In `cf piece call`, an address
  string at a declared reference position becomes a link
  (`runtime/piece/src/verb-input.ts:571`). The harness refuses an argument
  that embeds a JSON link (`runtime/cf-harness/src/tools/call-verb.ts:140-172`),
  which is a guard against the same reading.
- Answered by: ADDR-16, CALL-4, DATA-60.

### E-022 A space written as a name resolves to a key derived from a public passphrase
- Found: `legacySpaceDid` derives a space's key from the passphrase
  `"common user"` and the name (`base/identity/src/legacy-space.ts:20-34`),
  so anyone can compute it. New spaces have random keys and no name. A name
  nobody has used can be initialized by anyone with an access list of their
  choosing, because the space's own key is owner at sequence 0
  (`runtime/memory/v2/server.ts:5194-5199`). The last point is from reading
  the server and was not run.
- Answered by: ADDR-2, ADDR-20.

### E-023 Some locations carry rights: blob URLs, invitation links, webhook and ingest URLs
- Found: Anyone who knows a blob's identifier can fetch its bytes
  (`runtime/toolshed/routes/blobs/blobs.index.ts:221-222`). An invitation
  link holds its secret in the fragment
  (`runtime/memory/space-invites.ts:459-473`). A webhook is delivered with a
  bearer secret, and an ingest channel with a token
  (`runtime/toolshed/routes/webhooks/webhooks.handlers.ts:199-232`). In each
  case holding the string is the authority.
- Answered by: ADDR-18, SHARE-1, SHARE-6.

### E-024 One reference reader and at least six others that disagree with it
- Found: `parseCellReference` and `renderCellReference` are the reference
  pair (`runtime/runner/src/cell-reference.ts`), with a CI gate over
  documented examples. The shell's URLs, `parseFabricUrl`,
  `parseLLMFriendlyLink`, the command line's link endpoints, the mount's
  symbolic links, and `cf inspect` disagree with it on scope, deep paths,
  the segment after a slug, empty keys, the argument marker, and the pin.
  Several of these were traced and not run.
- Answered by: ADDR-8, ADDR-10, ADDR-11, ADDR-13.

### E-025 Resolution discloses existence, and a slug can be repointed
- Found: `runtime.spaceExists` treats a refusal as proof that an identifier
  is a space (`runtime/runner/src/runtime.ts:5375-5395`). A space never
  created grants an authenticated read, so a refusal tells any
  authenticated principal that a space exists (traced, not tested). The
  harness returns `unavailable` alike for an absent piece and a failed read
  (`runtime/cf-harness/README.md:49-62`) and never moves a bound slug. In
  `cf`, a taken slug is refused unless the command is given `--force`.
- Answered by: ADDR-7, ADDR-15.

### E-026 A deleted space is reported as deleted to every caller
- Found: A deleted space keeps a tombstone in place of its access list
  (`runtime/memory/acl.ts:37-54`). Every session is ended with the reason
  `"deleted"` in every mode (`runtime/memory/v2/server.ts:5874-5893`), and
  the shell shows "This space was deleted" to whoever opens it
  (`runtime/shell/src/views/BodyView.ts:362-373`). A caller with no role
  learns that the space existed. The CFC specification has one sentence on
  deleting a space.
- Answered by: SPACE-23.

### E-027 In the implementation head an instance's identifier is its root plan hash, and the only text form is for rows
- Found: The bootstrap route returns an instance identifier equal to the
  plan hash (implementation head `runtime/core/server/src/http.rs:745-768`),
  with one root instance per root plan per space. The only text form and
  parser is `cfrow1:` for a row (implementation head
  `runtime/core/ir/src/identity/mod.rs:27-71`). No parser exists for a
  space, an instance, a view, a verb, or a field.
- Answered by: ADDR-4, ADDR-6.

## Invocation and outcomes

### E-031 Tools write by paths that are not events
- Found: `cf cell set`, `cf piece apply`, `cf piece link`, `cf acl set` and
  `remove`, `cf cell set-label`, and the mount's value, namespace, and
  source writes commit directly from the client's transaction (labs-tools
  report, section 11). Lifecycle operations are `pattern.lifecycle`
  requests, and a served `setsrc` is a direct commit. The harness runs
  handlers and `run_pattern` in its own process
  (`runtime/cf-harness/src/fabric-session.ts:27-52`).
- Answered by: CALL-1, LIFE-49, LIFE-73.

### E-032 A lost response cannot be resolved: no idempotency key on a harness verb call or on setsrc, and no message that finds an outcome
- Found: The verb library accepts an invocation identifier, and the
  harness's `call_verb` passes none, so a call the model repeats is a
  second event (`runtime/cf-harness/src/tools/call-verb.ts:392-397`).
  `setsrc` has no request key. In the implementation head an outcome is
  found again only by sending the same event (implementation head
  `runtime/core/store/src/events/rows.rs:11-47`), an outcome goes only to
  the session that sent the event, and pending events are held in memory,
  so a page reload loses them.
- Answered by: CALL-6, CALL-7, CALL-10, CALL-18, CALL-20.

### E-033 What a caller is shown of an outcome is not defined
- Found: The harness maps a `withheld` handling to `status: "ok"` with text
  that whether it committed is not told
  (`runtime/cf-harness/src/tools/call-verb.ts:404-408`). `cf piece call`
  omits `result` for a receipt with no value, so `{}` and no result cannot
  be told apart (`runtime/cli/commands/piece.ts:1275-1289`). In the
  implementation head a committed outcome carries no result value
  (implementation head `runtime/core/server/src/protocol.rs:97-103`), and
  refusal strings tell a caller whether a named row was known.
- Answered by: CALL-13, CALL-15, CALL-16, CALL-17, LABEL-33.

### E-034 Delivery of an outcome after the caller's access changed is ruled nowhere
- Found: The CFC specification labels written values and releases at
  boundaries. It does not say whether the label of an outcome delivered
  later is fixed at commit (§8.9.4) or evaluated at delivery against
  current access (§8.2.5), and it does not cover a caller that lost access
  in between. The research recorded this as item N5.3 and proposed two
  rulings as R5.2.
- Answered by: CALL-21.

### E-035 A commit is taken for a completed effect, and a caller that stops waiting has no defined outcome
- Found: A verb call guarantees at most one commit and not at most one
  execution. On the served arm `committed` means the event is durable, and
  a replay can run the handler body again, so effects outside the
  transaction repeat (labs-tools report, section 5.5). The harness has no
  timeout and does not race a call against the run's abort, because a
  commit after a reported cancellation "would be a write the run reported
  as not made" (`call-verb.ts:388-391`).
- Answered by: CALL-24, CALL-25, CALL-26.

## Interface and reads

### E-041 A tool has to run a whole client runtime to learn what an instance offers
- Found: Every `cf` command that touches a live space builds a `Runtime` in
  its own process and reads names, slugs, links, and verb catalogs as
  documents (`runtime/cli/lib/piece.ts:768-948`). The harness gives the
  model a fixed table of tools
  (`runtime/cf-harness/src/tools/registry.ts:70-124`), and a verb listing
  is not filtered by what the principal may call. In the implementation
  head the plan holds a full interface definition (implementation head
  `runtime/core/ir/src/plan/mod.rs:534-544`) and no message returns it.
- Answered by: READ-4, READ-6, READ-9, READ-12.

### E-042 Commands that read also write or start computation
- Found: `cf wish` instantiates a pattern whose result cell is written into
  the space (`runtime/cli/lib/wish.ts:96-140`). `cf piece ls` opens every
  registered piece with reconcile and start, which can commit a source
  transition (`runtime/piece/src/ops/pieces-controller.ts:1057-1110`;
  traced, not run). The harness's `read_value` starts a piece that was
  never derived (`runtime/cf-harness/src/tools/read-value.ts:255-294`). The
  reads of `setsrc --check` can make the server compute and store values.
- Answered by: READ-7, READ-10, LIFE-67.

### E-043 Listings and metadata disclose what a caller may not read
- Found: `cf acl ls` shows every member to any reader, an unknown-verb
  error lists every verb name, and the mount's `entities/` directory lists
  every live identifier (labs-tools report, section 10.1). A piece search
  reads every registered piece and filters in the client. The CFC
  specification has no rule for interface metadata or for enumeration of
  spaces, instances, patterns, and verbs (items N4.1 and N4.2), and it
  leaves counters and cursors open (§14.3.7).
- Answered by: READ-1, READ-3, READ-6, READ-11, READ-13, READ-15, READ-16,
  CONN-4, CONN-11, SPACE-24.

### E-044 The harness reads once and workers poll
- Found: No harness tool subscribes, pages a list, or queries rows. The
  agent runner follows its queue with cell sinks, scans again on a change,
  and cannot tell a dead subscription from an idle queue
  (`runtime/agent-runner/src/agent-runner.ts:477-479`). CFS polls action
  cells with `cf cell get` because it has no push (Loom
  `piece-client.ts:1891-1896`).
- Answered by: READ-14.

### E-045 History is read only offline, by a tool with no access control
- Found: No `cf` command reads an earlier position online. A past state is
  read by `cf inspect value-at --seq` on a store file. The inspector shows
  every scope's values, every principal, and labels as text, with nothing
  withheld. Its remote mode downloads whole stores from a route that checks
  a list of principals and not the space's members
  (`runtime/toolshed/routes/storage/memory/memory-dump-policy.ts:9-34`).
- Answered by: READ-18.

## Spaces and membership

### E-051 "Owner" has several meanings
- Found: An owner is an entry in the access list. It is also every
  configured service principal, in every space, whatever the list says
  (`runtime/memory/v2/server.ts:5210-5259`), which the CFC specification
  grants through a predicate it does not define. It is the space's own key
  at sequence 0. For binding it is one chosen owner, the space's key or the
  first concrete owner in sorted order (`runtime/memory/acl.ts:79-88`). In
  the implementation head it is one configured principal per space
  (implementation head `runtime/core/server/src/auth.rs:91-104`).
- Answered by: SPACE-1, SPACE-12, SPACE-13, SPACE-14.

### E-052 A principal's own entry replaces the wildcard entry, and spaces are created with a wildcard write entry
- Found: The effective level is the principal's entry, else the entry for
  everyone (`runtime/memory/v2/server.ts:5181-5208`), so naming someone
  with read lowers them below what everyone has. Leaving is refused while
  an entry for everyone exists (`:5679-5702`). Spaces other than a home are
  created with the creator as owner and write for everyone (Weaver
  `docs/plans/fabric-profiles.md:324`). A space with history and no list
  grants read and write (`docs/specs/memory-v2/04-protocol.md:2499`).
- Answered by: SPACE-11, SPACE-19.

### E-053 No recovery or succession of owners, and several owners and the last owner are not ruled
- Found: A space keeps at least one concrete owner, enforced by the client
  and the server. Several owners are allowed and each acts alone. Nothing
  transfers ownership on loss or inactivity, and a person who loses every
  copy of the root key loses the home and every space where they were the
  only owner. The CFC specification does not rule on one owner removing
  another, a last owner, or a transfer (item N2.3).
- Answered by: SPACE-12, SPACE-13.

### E-054 A space is created by a client-signed genesis today and only by operator configuration in the implementation head
- Found: Today a client generates a key, opens a session as that key, and
  commits the access list, with the space's kind and reserved root accepted
  only on that commit (`runtime/runner/src/storage/v2.ts:2531-2610`,
  `runtime/memory/v2/server.ts:1264-1282`). Opening an identifier with no
  history creates nothing, except the person's own home. In the
  implementation head a space exists only where the operator's
  configuration lists it (implementation head
  `runtime/core/server/src/config.rs`).
- Answered by: SPACE-4, SPACE-5, SPACE-6, SPACE-7.

### E-055 A change to the access-control list ends every session of the space, including the writer's
- Found: The two reports differ. The Loom report says a write to the list
  revokes all live sessions on the space, and its sidecar opens again and
  retries once (Loom `share-substrate-sidecar.ts:486-491`, `:1548-1589`).
  The identity report, from the server's code, says the sweep visits every
  session, revokes those that no longer have read, and defers the writer's
  own revocation until after its response
  (`runtime/memory/v2/server.ts:5793-5865`). Nothing was run to decide
  between them.
- Answered by: SPACE-15.

### E-056 An owner can rewrite the list to bypass a root delegation, and a restore must not revert it
- Found: A profile's list names the profile's own key as owner, and the
  person acts through a root delegation. A holder can rewrite the list to
  name a person as owner and drop the profile's key, which ends every chain
  rooted at the space (`docs/specs/profile-delegation.md:576-625`). No
  other operation ends such a delegation. The CFC specification requires
  that a restore never changes the access list (§8.12.10), and a branch
  restore today leaves it untouched
  (`docs/specs/memory-v2/06-branching.md:800-806`).
- Answered by: SPACE-9, SPACE-20.

### E-057 Adding a member shows all existing data, which the CFC specification leaves unreconciled with its rule on audience growth
- Found: Adding a member gives access to all existing data with no
  relabeling (CFC specification `cfc/03-core-concepts.md:534-537`). The
  same specification treats a wider audience as a new release judgment
  (`cfc/05-policy-architecture.md:180-184`) and requires consent to bind an
  audience (`:265`). It does not say whether a member added later is
  covered by consent given earlier (item N2.6).
- Answered by: SPACE-18.

## Identity and delegation

### E-061 No device delegation exists: every device holds a copy of the person's root key
- Found: There is one key type and no device key. The device link carries
  the key's entropy in a URL fragment, and its file calls itself an interim
  mechanism (`runtime/shell/src/lib/device-link.ts:9`). Loom pairing
  returns the key itself (Loom `src/lib/loom_approver_enrollment.py:445`).
  No operation removes one device, and a root key cannot be revoked or
  rotated (`base/identity/README.md:170`).
- Answered by: IDENT-10, IDENT-18.

### E-062 Root delegations are signed by a discarded key, never expire, cannot be revoked, and are checked when a session opens
- Found: A profile's key signs the genesis and one delegation to the
  creator with no expiry, and is then released
  (`runtime/runner/src/storage/v2.ts:2485-2522`). The delegation cannot be
  issued again, shortened, or revoked. The server checks a chain when a
  session opens, holds the session to the earliest expiry, and stores
  neither the chain nor its identifiers
  (`runtime/memory/v2/session-open-auth.ts:394-489`). The implementation
  head has no delegation: it checks one signature against one server-wide
  list of principals.
- Answered by: IDENT-7, IDENT-8, IDENT-11, IDENT-18, IDENT-20, IDENT-21.

### E-063 Commits, user-scope keys, and principal atoms name the person's key and not the profile
- Found: Under a chain, a commit records the principal that opened the
  session, which is the person and not the profile
  (`runtime/memory/v2/engine.ts:230-233`). Per-user state is keyed by the
  same principal (`runtime/memory/v2.ts:165-197`), and CFC principal atoms
  resolve to the acting principal, which on a client is the person. A
  profile's access list hides its owner, and the data written in the
  profile does not.
- Answered by: IDENT-9, IDENT-12.

### E-064 There is no agent principal: the harness signs as the person and marks its own writes
- Found: The harness and the agent runner load the person's key from a
  file (`runtime/cf-harness/src/identity-key.ts:3-5`). The result writer
  sets its transaction's implementation identity to the `agent` builtin
  (`runtime/cf-harness/src/result-writer.ts:922`), and the research found
  no server check that a client may claim it. The CFC specification defines
  no agent or service principal (item N1.7) and does not rule whether an
  agent may issue an invitation or call a verb that changes access
  (candidate rulings R3.3 and R6.3).
- Answered by: IDENT-13, IDENT-15, IDENT-16, IDENT-17, SPACE-18, SHARE-5,
  SHARE-9, LIFE-69.

### E-065 One key type today, a hybrid identity proposed, and identity checks implemented outside one library
- Found: Labs main has one algorithm, Ed25519, and one identifier method.
  Pull request #10546, open and not on main, adds ML-DSA-65 keys, a second
  identifier method, and signature forms told apart by length. The
  implementation head's server does not use the identity package and
  verifies keys in Rust (implementation head
  `runtime/core/server/src/auth.rs:166-184`). CFS verifies signed requests
  in Python, and the Weaver restates the SDK's field rules in Swift.
- Answered by: IDENT-1.

### E-066 A private key is handed to a worker that serves any attached port
- Found: The shell sends the person's key pair to a worker in its
  initialization data (`runtime/runtime-client/src/protocol/types.ts:970-1265`).
  The worker handles every request type from any attached client, and
  "anything attached to the worker can grant `OWNER` in any space where the
  user holds it, other than the user's Home space"
  (`docs/features/host-embedding.md:603-606`). The Weaver hands the key to
  web content, where any same-origin document can read it as raw bytes
  (Weaver `apple/FabricShared/LoomSeamBearer.swift:771-781`).
- Answered by: IDENT-22.

## Sharing and invitations

### E-071 The invitation ledger is tables beside the store; redemption is one transaction and idempotent per identity; a restore can keep a member and lose the receipt
- Found: Invitations are rows in private tables of the space's database.
  They are not documents and belong to no branch
  (`runtime/memory/v2/invites.ts:241-262`). A redemption grants, records a
  receipt, and consumes a use in one durable transaction (`:358-797`). Its
  idempotency key is the pair of invitation and principal, and a retry
  never restores access an owner removed in between. A restore that keeps
  the member and loses the receipt makes a second submission return
  `invite-unavailable` (the Web Weaver reader's inference; no handling was
  found).
- Answered by: SHARE-3, SHARE-9, SHARE-10, SHARE-13.

### E-072 A preview needs no session and refuses uniformly, and the secret is in a link's fragment
- Found: A preview is signed by any identity and needs no session, and
  every reason it cannot be read returns the one refusal
  `invite-unavailable` (`runtime/memory/v2/invites.ts:498-558`). The link
  holds the secret only in its fragment. The shell removes it from the
  address before anything is awaited and redeems only when the person
  presses Join (`runtime/shell/src/lib/join-link.ts:21-37`). The space's
  identifier and the inviter still travel in the query.
- Answered by: SHARE-6, SHARE-8, SHARE-11.

### E-073 An invitation holds only while its issuer is an owner
- Found: An invitation is honored only while its issuer has an explicit
  owner entry. A change of the list retires the issuer's invitations in the
  same transaction, and restoring ownership later brings none back
  (`runtime/memory/v2/invites.ts:816-878`). A change made by another
  process is noticed later in a transaction of its own, so a process that
  stops in between leaves them active until the next change (`:880-901`).
- Answered by: SHARE-7.

### E-074 The steps after a redemption are separate and repaired by repeating
- Found: Readmitting the session, registering the space in Home's catalog,
  the chat manager's accept, the roster entry, and adopting a suggested
  profile are separate transactions, often in separate spaces
  (`runtime/runtime-client/src/backends/runtime-processor.ts:4485-4515`). A
  person with no Home is joined to nothing beyond the redemption. Each gap
  is repaired by opening the link again or by visiting the space. CFS adds
  durable local journals (Loom `src/lib/shares/direct.py:742-809`).
- Answered by: SHARE-18, SHARE-19.

### E-075 A private inbox works because its space grants everyone write
- Found: The inbox is a piece in a space created with write for everyone
  (`docs/features/private-inbox.md:730-737`). Write implies read, so anyone
  can read, rewrite, or remove every sender's offers, and the inbox has no
  limit on volume (`:1380-1394`). The CFC specification has no rule that
  admits a write by a principal with no role and no capability to write
  without reading (items N9.1 and N9.2).
- Answered by: SHARE-14, SHARE-15, SHARE-16, SHARE-17.

### E-076 A direct offer is three steps that do not commit together, and intake runs only in the receiver's client
- Found: `offerSocialSpace` grants the principal, adds the roster entry,
  and delivers a row into the receiver's inbox, stopping at the first
  failure (`runtime/piece/src/ops/social-space-membership.ts:193-350`).
  Each step is idempotent, and a retry passes `grant: false` so that it
  does not restore access someone removed. The intake that moves an offer
  into Home runs only in a client worker, so an offer waits until the
  receiver opens the shell (`runtime-processor.ts:3422`).
- Answered by: SHARE-18, SHARE-19.

### E-077 A standing share is consented once against an audience that later grows
- Found: Connector data reaches a Loom's space through one document per
  owner whose label admits the owner or the space
  (`runtime/runner/src/cfc/standing-share.ts:351-366`). The space clause is
  evaluated against the access list at read time, so a member added later
  reads it with no new consent. CFS records the consented audience once and
  never compares it again (Loom `sheets.py:646-665`). Its only check on
  widening makes an inviter repeat a digest of what the Loom shares (Loom
  `src/lib/loom_shares.py:2321-2380`).
- Answered by: SPACE-18, and the row "Adding a member as a release" under
  "Rulings needed" in module 21. No failure table cites this entry.

### E-078 Meeting-room allocation is state of the host outside any space, and product logic lives in the runtime
- Found: The allocator keeps a table in a database beside the store,
  outside any space, and creates spaces of kind `loom`
  (`runtime/toolshed/lib/meeting-rooms.ts:131-152`, `:254`). It has no
  release, expiry, or takeover. The Labs document says CFS does not call it
  yet, and CFS does (Loom `src/lib/loom_commands.py:18577-18611`). The Loom
  root pattern, a Loom pairing client, and the standing-share module are
  also in Labs main.
- Answered by: SHARE-2.

## Lifecycle and administration

### E-081 `setsrc --expect` is a compare-and-swap on the compiled identity with no request key
- Found: `--expect` compares the identity of the compiled module graph and
  its export symbol with the pattern pointer read at the start. It is not a
  hash of the source text. Any write to the source state between the read
  and the commit is refused as `source-moved`, and a retry after an unknown
  outcome runs the update again (labs-tools report, section 5.2). In the
  implementation head `expected_plan_hash` checks the compile's result and
  not what the space runs (implementation head
  `runtime/core/server/src/http.rs:1074-1163`).
- Answered by: LIFE-63, LIFE-64, LIFE-65, LIFE-66, READ-5.

### E-082 History, a fork at a step, and restoring one pattern version have a product surface and no protocol in the implementation head
- Found: The shell's history panel lists steps, shows the application at an
  earlier step on a temporary fork, restores a space's documents to a step,
  and restores one piece's pattern version with a warning and an override
  (`RootView.ts:987-1040` in `runtime/shell`). Only the shell's runtime
  processor calls the history and branch commands
  (`runtime-processor.ts:4939-5033`). The implementation head has no undo,
  no branch, no rehearsal, and no migration of rows across a layout change.
- Answered by: LIFE-68, LIFE-69, LIFE-70.

### E-083 Instances an agent or a tool made cannot be listed or removed
- Found: A piece that `run_pattern` creates is not registered in the
  space's list. It has no timeout, no deletion, and no garbage collection
  (`runtime/cf-harness/docs/IMPLEMENTATION_PROFILE.md:440-448`). The
  harness's own document says a tool that enumerates a space from the piece
  list "must not assume the list is exhaustive". A slug cannot be released.
- Answered by: LIFE-68, LIFE-69.

### E-084 The source of a pattern with no instance, and the pattern index as a separate service
- Found: `getsrc` reads source through a piece, `setsrc` never creates one,
  and a served request for a piece that does not exist returns
  `piece-not-found`. A refused update can leave its compiled program stored
  in the space. The pattern index is a separate HTTP service with its own
  delegation chains (`runtime/pattern-index/src/client.ts`). The CFC
  specification does not say who may read source or plan bytes (item N8.3,
  candidate ruling R8.4).
- Answered by: LIFE-72.

## Surfaces

### E-091 The agent harness is an in-process client, and the agent request pipeline's states and leases differ from the effects module
- Found: A harness session wraps a whole Labs runtime
  (`runtime/cf-harness/src/fabric-session.ts:27-52`). An `agent()` request
  becomes a record in the requesting space and an entry in a queue in the
  home space. A runner claims a record by compare-and-set with a lease, and
  the record passes through seven states
  (`runtime/agent-runner/src/agent-runner.ts:549-581`). EFFECT-48 names a
  sink request and leaves the record, queue, lease, cancel, and progress
  unspecified.
- Answered by: the coverage matrix of module 24 (no failure table cites it).

### E-093 The mount replies before it commits and refuses writes by default
- Found: Every mutating operation of the mount replies with success and
  then acts in the background, so an error after the reply reaches only a
  log (`operations.ts:1760-1803` in `runtime/fuse`; traced). With no mode
  set, the mount requires a prepare record for every node, and those arrive
  only by an extended attribute that is refused unless a flag is given, so
  every data write is refused (traced, not run).
- Answered by: LIFE-73.

### E-094 The inspector has its own decoder and a remote fetch that ignores a space's members
- Found: The inspector rebuilds state with code of its own, kept equal to
  the engine by a parity test, where LIFE-50 says one decoder. Its remote
  mode uses a plain fetch with no https rule and sends unsigned when no
  identity is configured. The server route checks a list of principals and
  not the space's access list, and has no cap on size or concurrency
  (`runtime/toolshed/routes/storage/memory/memory-dump-policy.ts:9-34`;
  traced).
- Answered by: LIFE-74.

### E-095 An embedding host drives the runtime through one function and checks labels before sending values out
- Found: The root document that CFS serves to the Weaver exposes one
  function whose `mode` field selects the operation: open a pane, describe
  views, subscribe, send, send a reviewed action, wish, and blob operations
  (Loom `src/services/local-loom-ui/pattern-family.js:2087`). The embedding
  contract numbers thirteen seams, among them a label read used as a check
  before a value leaves the runtime
  (`docs/features/host-embedding.md:27-46`).
- Answered by: the coverage matrix of module 24 (no failure table cites it).

### E-096 Services outside any space: blobs, webhooks, ingest channels, OAuth, model and web tools
- Found: One server process serves the shell's files, the memory socket,
  services per space (blobs, invitations, webhooks, ingest channels, OAuth
  for eight providers), and services of the deployment that belong to no
  space (model calls, images, transcription, web search, link preview,
  sandbox execution, meeting rooms) (`runtime/toolshed/app.ts:37-71`). The
  routes per space read the access list from the local process store, so
  they assume the space lives in the same process.
- Answered by: the coverage matrix of module 24 (no failure table cites it).

### E-097 CFS reaches the runtime through a headless sidecar with about seventy operations
- Found: CFS keeps one headless Labs runtime running and sends it requests
  as lines of JSON, with events sent back unasked (Loom
  `share-substrate-sidecar.ts:1029-1546`). About seventy operations wrap
  SDK calls, and about 25 modules import Labs internals by relative path.
- Answered by: the coverage matrix of module 24 (no failure table cites it).

### E-098 Every client stores today's addresses
- Found: Loom records, suggestion tiles, harness subjects, and join
  receipts hold `pattern:<space>/<piece>` references (Weaver
  `shared/HarnessPolicy.swift:234-250`). Web Weaver keeps page URLs with
  piece identifiers in bookmarks and in a list of recent spaces. infra uses
  the last character of a space identifier as its routing key, and stores
  are files named by the identifier. Each stops working at the cutover
  unless a new contract replaces it.
- Answered by: ADDR-20, LIFE-31, and the coverage matrix of module 24 (no
  failure table cites it).

### E-099 Operations: no automated backup of space stores, reconnection of every client on a deploy, and peer identities written into configuration
- Found: No automated backup or snapshot exists for the Estuary, Rapids, or
  Ocean space stores. An Estuary deploy restarts every unit, no server
  drains its connections, and every client reconnects. Loom holds
  Estuary's server identifier as a constant (Loom
  `src/lib/toolshed_trust.py:61-65`), and Estuary names Loom's service
  identifier in its configuration, so rotating either key breaks the other
  until both are edited. The research found no rotation procedure for
  Estuary's server identity.
- Answered by: the coverage matrix of module 24 (no failure table cites it).
