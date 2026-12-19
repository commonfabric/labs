---
status: historical
created: 2026-12-12
archived: 2026-12-19
reason: "Implementation plan for the compiled row runtime at cutover."
---

# The contracts lane

Part of [the implementation plan](README.md). It builds what a program
other than the browser needs in order to connect to the engine, name
things in it, find out what an instance offers, call a verb and learn what
happened, create and administer a space, act for a person, and share. It
then moves each surface that has to work at the cutover onto those
contracts: the `cf` command, the file-system mount, the inspector, the
shell, and the agent harness, and it gives the products outside this
repository a kit to check themselves against.

Specification: [Connection and
compatibility](../../../specs/compiled-row-runtime/17-connection-and-compatibility.md),
[Addresses](../../../specs/compiled-row-runtime/18-addresses.md), [Interface and
reads](../../../specs/compiled-row-runtime/19-interface-and-reads.md), [Invocation
and outcomes](../../../specs/compiled-row-runtime/20-invocation-and-outcomes.md),
[Spaces and
membership](../../../specs/compiled-row-runtime/21-spaces-and-membership.md),
[Identity and
delegation](../../../specs/compiled-row-runtime/22-identity-and-delegation.md),
[Sharing and
invitations](../../../specs/compiled-row-runtime/23-sharing-and-invitations.md),
the administration section of [Lifecycle and
migration](../../../specs/compiled-row-runtime/13-lifecycle-and-migration.md#administration),
and the matrix in [Surfaces](../../../specs/compiled-row-runtime/24-surfaces.md).

## Why this is a lane and not a late milestone

A client with no core is the smallest client there is. It is the cheapest
way to drive a server in a test, and the inspector is the cheapest way to
see what a store holds while the store is being built. Both are useful
from the first slice, and neither is useful only at the end. The contracts
are also where a mistake is most expensive to correct late: the handshake,
the form of an address, and the parts of an outcome are in every message a
client stores or sends, and the surfaces outside this repository are built
against them.

So the packages that serve a client start when the first server host
exists, the packages that need no engine start earlier, and each package
names the milestone it needs. The tools are not a package of the
lifecycle milestone. [M11.5](m11-lifecycle-and-rewrite.md) checks them
against a space the transition wrote.

## Work packages

C.1 and C.4 need no engine and start when M1's gate holds. C.0 starts when
M2's gate holds and is done before M3.5 and M3.6 add the first messages, and
so before the core lane adds a field of an outcome, a check of ownership, or
a check of a signature. The other packages each need the milestone they name
and the packages they name. Packages that own different files run at the
same time.

| Package | Needs | Owns |
| --- | --- | --- |
| C.0 What the other packages are built on | M2, and before M3.5 and M3.6 | The message envelope, the root instance's row, the outcome record, the role function, the identity library's use |
| C.1 Vectors and the client driver | M1 | The vector files and a test driver |
| C.2 Sessions | M3, C.0, C.1 | The handshake in the server and the client transport |
| C.3 Builds and assets | M8, C.2 | The manifest and the engine client's reload |
| C.4 The address codec | M1 | One reader and writer per language |
| C.5 Resolution and names | M5, C.2, C.4 | `resolve`, and the `names` relation |
| C.6 Describing and reading | M4, C.5 | `describe`, the `once` flag, projections, `row` |
| C.7 Outcomes | M3, C.2 | Results, what a sender is shown, the `outcome` query |
| C.8 Spaces and members | M6.4, C.7 | `create`, the member relation, the space instance |
| C.9 Identity and delegation | C.8 | Statements, chains, revocation |
| C.10 Invitations and senders | C.9, M8 for evidence | Invitations, redemption, the `sender` role |
| C.11 Administration | M7, C.8, and M11.3 for branches | Revisions, conditions, lineages, instances, branches |
| C.12 The command line | C.5 to C.7, then each of C.8 to C.11 for its commands, and [M11.9](m11-lifecycle-and-rewrite.md) for the commands of FOLLOW-53 | A client library and the `cf` binary, both in Rust |
| C.13 The inspector and the mount | M2 for the inspector, C.6 and C.7 for the mount | `runtime/state-inspector/`, `runtime/fuse/` |
| C.14 Across servers | M10, C.8, C.9 | The two-server cases |
| C.15 The shell | M8, C.3, C.9, C.10 | Device keys, the join page, reload |
| C.16 The agent harness | M9, C.6, C.7, C.9 | `runtime/core/harness/fabric/` |
| C.17 The home pattern and the shipped protocols | M7, C.10 | The patterns that list a person's spaces and offers |
| C.18 The conformance kit | C.2 to C.11 | A scripted run for clients outside this repository |
| C.19 The deployed path | C.2 to C.18, C.20 | The server's one form, each surface's shipped entry point, and the removal of what only tests reach |
| C.20 Pattern tests | The pattern compiler of the language lane, C.8, C.11 apart from its branches, C.12 | The test functions, their lowering to a test plan, and the runner |

### C.0 What the other packages are built on

- [ ] **Goal.** Five properties that every later package and every later
      milestone of the core lane relies on, each of which is cheap while
      little is built on it:
      1. Every message has a kind, a length, and tagged fields a reader
         skips (CONN-2, CONN-6).
      2. The root instance is a row with a minted identifier, like every
         other instance, and nothing names an instance by a plan's hash
         (ADDR-6).
      3. The recorded outcome is a record that holds a result value, the
         rows created, and a reason class, and a reason is never free
         text (CALL-11 to CALL-14).
      4. One function of the core, from a principal and a space to a
         role, makes every check of what a principal may do, and the
         member relation has its place in the monotone plane (SPACE-9,
         SPACE-15).
      5. A principal is an ML-DSA-65 identifier, every signature
         (beside its key or key-indexed) is verified through the identity
         library, a session keeps its signing key apart from its principal,
         and no field's limit is below a signature's length (IDENT-1,
         IDENT-4, IDENT-23).
- **Read first.** The requirements named above, with their sections.
  The hybrid identity specification (`docs/specs/hybrid-identity.md`,
  which pull request commonfabric/labs#10546 adds).
- **Files owned.** The message codec in `runtime/core/abi/` and its
  TypeScript counterpart, the instance table and the outcome record in
  `runtime/core/store/`, a new `runtime/core/identity/`, and the one
  module of the core that returns a role.
- **Rules.** This package adds no message and no verb. The handshake is
  C.2, the outcome query is C.7, and the member relation's verbs are
  C.8. Until C.8 fills the member relation, the role function reads the
  one owner each space has, and it is still the only code that does. A
  marker is spelled as rule 7 of [the plan](README.md) says.
- **Tests.** T-CONN-1 for the envelope, T-ADDR-9 for the root instance
  through an upgrade, T-CALL-1 for a result and T-CALL-8 for reasons,
  and T-IDENT-13.
- **Done when.** A search of the sources finds no decoder that reads a
  message by position alone, no use of a plan's hash as an instance, no
  outcome built from a string, no check of ownership outside the role
  function, and no verification of a signature outside the identity
  library.

### C.1 Vectors and the client driver

- [ ] **Goal.** One file of vectors for every message kind (including
      opening `micro` frames for both instance and complete rotated
      row-bound targets showing every `CONN-6` envelope byte without
      `request_id`, `session_slot`, `burst_slot`, `burst_seq`,
      `space_digest`, `plan_hash`, `instance`, `handler`, `owning_row`,
      `burst_id`, `after_burst_id`, `created_at_ms`, and 16-byte MAC within
      `<= 256` bytes of framing overhead apart from `step_bytes`, plus
      `step_bytes`; continuation `micro` frames showing the `CONN-6`
      envelope without `request_id`, `session_slot`, `burst_slot`,
      `burst_seq`, and 16-byte MAC within `<= 36` bytes of framing overhead
      apart from `step_bytes`, plus `step_bytes`; `seal`; standalone
      single-event burst recovery with `client_event_id = burst_id`,
      optional `after_burst_id`, and `sealed_burst = None`; implicit
      `LiveBurst` and `ReplayBurst` events; a rejected `~space/grant`
      carrying `sealed_burst`; installing `save` signatures; recovery
      responses and outcomes for `budget` with bound `batch-pair`,
      `expired-burst`, and `stale-render`; and a mixed trace of per-burst
      `CLIENT-113` hash-chain steps from $H_0$ showing the exact
      `step_bytes_i` input and resulting head $H_i$ at each step), one for
      addresses, one for signatures beside their keys, key-indexed signatures,
      delegations, and control statements, and one for release statements,
      retractions, deprecations, and hand-overs, each with accepted and
      refused cases, and a row client in Rust and in TypeScript that tests
      use to drive a server.
- **Read first.** CONN-2, CONN-6, ADDR-13, IDENT-1, FOLLOW-3 to FOLLOW-6.
- **Files owned.** `runtime/core/abi/vectors/`,
  `runtime/client/src/driver/`.
- **Rules.** A vector is written before the code that reads it. The Swift
  reader is not in this repository. The kit of C.18 gives it the same
  files.
- **Tests.** T-CONN-1, T-ADDR-1, T-IDENT-1, T-FOLLOW-1.

### C.2 Sessions

- [ ] **Goal.** The server description, features, `challenge`, `open`,
      `welcome`, `refused`, renewal, `closing`, the keyed token, a slow
      session that is resynchronized and not closed, and several
      sessions on one connection (CONN-1 to CONN-18, CONN-24).
- **Read first.** Connection and compatibility, to "Ending a session".
  Server host: "Transport", "Sessions".
- **Files owned.** `runtime/core/server/src/session/`, the message kinds
  in `runtime/core/abi/`, `runtime/client/src/host/transport.ts`.
- **Rules.** Every message gains its kind, its length, and a list of
  tagged fields before any other package adds a message. No code path
  that decides compatibility reads a build identifier. C.2 runs with
  direct-principal sessions (including two distinct direct principals on one
  connection in T-CONN-16, and the person-session, session-number isolation,
  and bound cases of T-CONN-14); T-CONN-6's sender-only `outcome`-first
  restore case completes in C.8, its reviewed-action gesture-claim restore
  case in [M8.6](m8-client.md), and its effect-dispatch count assertion in
  [M9.2](m9-effects-and-agents.md),
  and the delegation-chain expiry bound
  of T-CONN-7 and the second profile session with a control statement and
  chain-refusal sub-cases of T-CONN-14 complete in C.9.
- **Tests.** T-CONN-2 to T-CONN-7, T-CONN-11, T-CONN-12, T-CONN-14,
  T-CONN-16. T-CONN-13 with C.19.

### C.3 Builds and assets

- [ ] **Goal.** A manifest per build, files served by digest for the
      stated time, a core that refuses plans of a profile it lacks, and an
      engine client that keeps its unsettled events across a reload
      (CONN-19 to CONN-22).
- **Read first.** Connection and compatibility: "Builds and assets".
  Client and rendering: "Pending events".
- **Files owned.** The build script and the asset routes of the server,
  `runtime/client/src/boot/`.
- **Tests.** T-CONN-8 to T-CONN-10.

### C.4 The address codec

- [ ] **Goal.** One reader and one writer of addresses in Rust and in
      TypeScript, strict and lenient, with the canonical encoding (ADDR-1
      to ADDR-13, ADDR-20, ADDR-21).
- **Read first.** Addresses, to "One encoding".
- **Files owned.** `runtime/core/address/`,
  `runtime/client/src/address/`.
- **Rules.** `deno task check-address-examples` is taught the form of
  module 18 in the same change, so a document that writes an address is
  checked by the new reader.
- **Tests.** T-ADDR-8. T-ADDR-1 with C.1.

### C.5 Resolution and names

- [ ] **Goal.** `resolve` and `resolved`, the session's set of
      identifiers, field and export names through the lock, the reserved
      entities, and the `names` relation with its verbs (ADDR-14 to
      ADDR-19).
- **Read first.** Addresses: "Resolution". Data model: "References".
  Client and rendering: CLIENT-18.
- **Files owned.** `runtime/core/server/src/resolve/`,
  `runtime/core/store/src/names/`.
- **Tests.** T-ADDR-3 to T-ADDR-7, T-ADDR-9, T-ADDR-10, and T-CALL-12's
  address-resolution cases.

### C.6 Describing and reading

- [ ] **Goal.** `describe` and `described`, a read by the `once` flag,
      projections, rows sent to a row client with no plan, the `row`
      query, and listings as row-set reads (READ-1 to READ-18).
- **Read first.** Interface and reads. Compiler and plan: PLAN-51,
  PLAN-52, PLAN-96. Labels and policy: "Row-set reads", "Projections".
- **Files owned.** `runtime/core/server/src/describe/`, the read path of
  the server's queue worker.
- **Rules.** The descriptions of READ-5 come from the compiler, so
  T-READ-8 is written here and passes when [M7](m7-compiler.md) emits
  them. Until then `described` carries none.
- **Tests.** T-READ-1 to T-READ-8.

### C.7 Outcomes

- [ ] **Goal.** A verb's result in its outcome, the dispositions and the
      reason classes, the three delivery checks, `Undisclosed` and
      `Withheld`, and the `outcome` query (CALL-1 to CALL-27).
- **Read first.** Invocation and outcomes. Store and commit: "Events".
  Labels and policy: "Observations".
- **Files owned.** `runtime/core/store/src/events/`, the outcome types in
  `runtime/core/abi/`, `runtime/client/src/host/pending-events.ts`.
- **Rules.** The cases of T-CALL that need an effect are completed in
  [M9](m9-effects-and-agents.md), the authorized second-principal cases of
  T-CALL-2 and T-CALL-3 and the space member-removal case of T-CALL-6 in C.8
  (single-owner retry isolation and label-access withdrawal are tested
  here), the live plan-upgrade queue and restart cases of T-CALL-9 and
  T-CALL-11 in [M7.12](m7-compiler.md) and
  [M11.2](m11-lifecycle-and-rewrite.md) (argument-contract comparison on
  hand-written plans is tested here), the live reviewed-gesture and
  speculative-burst cases of T-CALL-8 and T-CALL-11 in
  [M8.6](m8-client.md) (with T-CALL-11's effect-dispatch restore assertion in
  [M9.2](m9-effects-and-agents.md); their outcome records and wire reason
  encodings are tested here), T-CALL-12's address-resolution cases with C.5, T-CALL-14's
  live two-server freshness-fence refusal and retry in
  [M10.5](m10-two-servers.md) (the `unavailable` outcome record is tested
  here), and the command-line and setup-tool cases of T-CALL-1 and T-CALL-4
  in C.12. Each is written here.
- **Tests.** T-CALL-1 to T-CALL-14.

### C.8 Spaces and members

- [ ] **Goal.** `create` from a signed genesis, the member relation in
      the monotone plane, roles checked at each use, the space instance
      with its views and verbs, evidence for its reviewed verbs, and
      deletion (SPACE-1 to SPACE-25).
- **Read first.** Spaces and membership. Labels and policy: "Grants and
  revocation". Server host: "The directory".
- **Files owned.** `runtime/core/store/src/members/`,
  `runtime/core/exec/src/space_instance/`,
  `runtime/core/server/src/directory/`.
- **Rules.** After this package no space is made by configuration, and
  the setup tool sends `create`. The reviewed verbs need evidence, which
  [M8.6](m8-client.md) supplies for the shell: T-SPACE-7's shell surface is
  completed there. The evidence of SPACE-25 needs no template and is built
  here for `grant`, `revoke`, and `delete` (driving T-LABEL-43's
  10,000-member wave before M6.6), while T-SPACE-5's statement-removal case
  and the delegation cases of T-SPACE-7 and T-SPACE-12 complete in C.9, the
  `sender`-role case of T-SPACE-3 and the `invite`, `sender`, and
  invitation-view cases of T-SPACE-12 and T-SPACE-13 in C.10, saving a
  pattern in [M7.12](m7-compiler.md) and C.11, terminal prompts in C.12, and
  point-in-time `LIFE-24` recovery (`recover`) in
  [M11.3](m11-lifecycle-and-rewrite.md).
- **Tests.** T-SPACE-1 to T-SPACE-10, T-SPACE-12, T-SPACE-13, T-CONN-6's
  sender-only `outcome`-first restore case, the authorized
  second-principal cases of T-CALL-2 and T-CALL-3, T-CALL-6's space
  member-removal case, and T-LABEL-43's 10,000-member `~space/grant` and
  `~space/revoke` wave cases.

### C.9 Identity and delegation

- [ ] **Goal.** The identity library in Rust for ML-DSA-65 principals,
  delegations, chains, control statements, the session's principal, the
  narrowing of a session that acts for another, a session's stated scope,
  revocation recorded in the issuer's home space, and a profile's session
  that reads for its person (IDENT-1 to IDENT-24, apart from IDENT-21).
- **Read first.** Identity and delegation. Server host: SERVER-13 to
  SERVER-15.
- **Files owned.** `base/identity/` for the TypeScript library,
  `runtime/core/identity/` for the Rust library,
  `runtime/core/server/src/session/chain.rs`.
- **Rules.** Every rule of this module apart from IDENT-24 has a row with
  no ruling, and each of their sites carries its marker (rule 7 of
  [the plan](README.md)). IDENT-24 is ruled by the owner: it holds with no
  setting, and its sites carry no marker.
- **Tests.** T-IDENT-2 to T-IDENT-8, T-IDENT-11, T-IDENT-12, T-IDENT-14,
  the delegation-chain and profile control-statement cases of T-CONN-7 and
  T-CONN-14, T-SPACE-5's statement-removal case, and the delegation cases of
  T-SPACE-7 and T-SPACE-12. T-IDENT-1 with C.1, and T-IDENT-13 with C.0.

### C.10 Invitations and senders

- [ ] **Goal.** Invitations, redemption in one transaction, the preview,
      withdrawal with the issuer's ownership, and the `sender` role with
      its bounds, each behind its setting (SHARE-1 to SHARE-17, SHARE-22).
- **Read first.** Sharing and invitations. Labels and policy: "Settings
  for proposed relaxations".
- **Files owned.** `runtime/core/store/src/invitations/`, the verbs of
  the space instance that this module adds.
- **Rules.** The compiler lowers `AdmitsSender` into the requirements of
  the plan's interface (SHARE-22). The server evaluates no export of a
  pattern to decide who may call a verb.
- **Tests.** T-SHARE-1 to T-SHARE-10, T-SHARE-12, T-SHARE-13, T-SPACE-3's
  `sender`-role case, and the `invite`, `sender`, and invitation-view cases
  of T-SPACE-12 and T-SPACE-13.

### C.11 Administration

- [ ] **Goal.** A revision per lineage, a save's condition, its client
      event identifier and its `check` flag, the views and verbs of
      LIFE-68 and LIFE-69, messages that name a branch, and no write by
      address (LIFE-63 to LIFE-74).
- **Read first.** Lifecycle and migration: "Saving a pattern",
  "Administration", "Undo and branches".
- **Files owned.** `runtime/core/server/src/source/`,
  `runtime/core/store/src/binding/`.
- **Rules.** The branch cases need
  [M11.3](m11-lifecycle-and-rewrite.md). T-LIFE-22 is written here and
  passes then.
- **Tests.** T-LIFE-16 to T-LIFE-20, T-LIFE-22, and T-SPACE-5's
  second-owner `save` case.

### C.12 The command line

- [ ] **Goal.** `cf` is a binary in Rust and a row client. It has the
      commands of LIFE-53, LIFE-75, and FOLLOW-53, prints canonical
      addresses,
      journals an event before it sends it, and exits with a status per
      outcome. It is built on a client library in Rust that holds what
      every command needs: the session and its handshake, a chain of
      delegations, resolve, describe, read, follow, call, the journal and
      the outcome query, `save`, and evidence from a terminal.
- **Read first.** Surfaces: "The command line". Invocation and outcomes:
  "Four callers".
- **Files owned.** `runtime/core/client/` for the library and
  `runtime/core/cf/` for the binary.
- **Rules.** The library uses the codec, the address reader, and the
  identity library of C.0 and C.4 and holds no second copy of any of
  them. The agent harness, the mount, and the
  shell keep the TypeScript row client, and the vectors of C.1 and the
  kit of C.18 hold the two clients to one behavior. The package starts
  with resolve, describe, read, and call, and adds a command when the
  package among C.8 to C.11 that serves it lands. The commands of
  FOLLOW-53 are added when [M11.9](m11-lifecycle-and-rewrite.md) serves
  their verbs and views. The test command is C.20's. A live document
  describes each command.
- **Tests.** T-LIFE-11, T-ADDR-2, T-FOLLOW-16, the command-line and
  setup-tool cases of T-CALL-1 and T-CALL-4, and T-SPACE-12's
  terminal-prompt case.

### C.13 The inspector and the mount

- [ ] **Goal.** The inspector reads a space's file offline through the
      core's decoder and shows what LIFE-51 and LIFE-74 list. The mount is
      a row client that returns from a write after the outcome.
- **Read first.** Lifecycle and migration: "Tools", LIFE-73, LIFE-74.
  Surfaces: "The inspector", "The file-system mount".
- **Files owned.** `runtime/state-inspector/`, `runtime/fuse/`.
- **Rules.** The inspector is built as soon as [M2](m2-store-and-commit.md)
  has a store, and each later milestone adds what it stores.
  [M11.9](m11-lifecycle-and-rewrite.md) adds the follows, the upgrade
  records, and the check of each link of a succession that a follow
  admitted (FOLLOW-30), which is a case of T-FOLLOW-7.
- **Tests.** T-LIFE-21.

### C.14 Across servers

- [ ] **Goal.** A role revoked in a source space reaches a mirror, and a
      revocation in a home space on another server stops a session,
      within the lease (SPACE-15, IDENT-21).
- **Read first.** Across spaces and servers: "Mirrors and leases",
  "Revocation".
- **Files owned.** Cases in the two-server harness of
  [M10](m10-two-servers.md).
- **Tests.** T-SPACE-11, T-IDENT-10.

### C.15 The shell

- [ ] **Goal.** The shell holds a device key and a delegation and no root
      key, gives no key to a page it embeds or a host that embeds it,
      handles a link that carries an invitation's secret as SHARE-6 says,
      and reloads as CONN-21 says.
- **Read first.** Surfaces: "The shell". Identity and delegation:
  IDENT-10, IDENT-22.
- **Files owned.** `runtime/shell/`, `runtime/lib-shell/`.
- **Tests.** T-IDENT-9. The shell cases of T-SHARE-5 and T-CONN-10.

### C.16 The agent harness

- [ ] **Goal.** The harness's ordinary run opens a row session when
      `--fabric-space` names a row address. It verifies the required
      deployment DID, signs with its own key, acts for the person under
      a delegation and states its bound on reads. The model loop builds
      its tools from `described` and derives each call's identifier.
- **Read first.** Surfaces: "The agent harness". Effects and agents:
  "The agent harness", "Tools". Identity and delegation: "Acting for a
  principal".
- **Files owned.** The [Fabric provider](harness-lane.md#h7-the-fabric-provider)
  under `runtime/core/harness/fabric/`.
- **Tests.** Run the binary's `fabric` integration tests against a signed
  deployment. Check delegation and mismatched deployment identities.

### C.17 The home pattern and the shipped protocols

- [ ] **Goal.** A home pattern that lists a person's spaces and the
      offers sent to them, and the join protocol, each step with a
      derived identifier (SHARE-18 to SHARE-21).
- **Read first.** Sharing and invitations: "Product protocols".
- **Files owned.** The home pattern under `patterns/system/`.
- **Rules.** Nothing here adds a relation, a verb, or a route to the
  core or the server (SHARE-2).
- **Tests.** T-SHARE-11, and T-SHARE-14 with the shell's surface of M8.6.

### C.18 The conformance kit

- [ ] **Goal.** A scripted run that a client outside this repository
      executes against a test deployment and that reports, for each row
      of the matrix in Surfaces, whether the client passed: connect,
      resolve, describe, read, follow, call, lose a response and find the
      outcome, create a space, invite and redeem, act under a
      delegation, and survive a restart and a changed generation.
- **Read first.** Surfaces. Verification: VERIFY-18.
- **Files owned.** `runtime/client/conformance/`, and a live document
  that says how to run it.
- **Rules.** The kit ships the vector files of C.1 unchanged. It tests a
  client's use of the contracts and nothing of the client's own
  behavior.
- **Done when.** The command line, the mount, the harness, and the shell
  pass it in this repository's own lanes, and the inspector passes the
  rows of its matrix on a copy of the file of the deployment the kit ran
  against.

### C.19 The deployed path

- [ ] **Goal.** The binary a deployment starts serves every contract of
      this lane in one form (CONN-23), each surface's shipped entry point
      uses its adapter, and each test of this lane that VERIFY-23 covers
      drives that path.
- **Read first.** Connection and compatibility: CONN-23. Verification:
  VERIFY-17, VERIFY-23. Surfaces.
- **Files owned.** The server's entry point and configuration, and the
  entry points of the command line, the mount, the shell, and the agent
  harness.
- **Rules.** This package adds no contract. It removes the single-space
  and configured forms of the server, the configuration that names
  principals, owners, spaces, and plans, the handshake that is not the
  one of module 17, every route of the operator's that changes a
  space's state, and every file of a space's state kept beside its
  store, other than the restore journal that the directory keeps
  (SPACE-20, SERVER-48). A library that only a test constructs is either put
  on the binary's path or removed. A test that called a function of the
  server's crates is moved to a socket, or kept as a unit test and not
  counted for the requirement.
- **Tests.** T-CONN-13. Each test of this lane of what a client is sent
  or may do runs again against the binary, and each test of a surface
  runs again from the surface's shipped entry point (VERIFY-23). A test
  of a codec against its vectors, and any other test of a function that
  its requirement is about, stays a unit test.
- **Done when.** A search finds no constructor of a contract's library
  that only tests call, no configuration key outside the list in the
  specification, and no production code of a surface that its shipped
  entry point does not reach.

### C.20 Pattern tests

- [ ] **Goal.** A pattern's author writes a test file beside the pattern
      in the pattern language and runs it with one command, with no
      server process and no browser (LIFE-78 to LIFE-83).
- **Read first.** Lifecycle and migration: "Pattern tests", "Rewritten
  patterns". Spaces and membership: SPACE-25.
- **Files owned.** The test functions in the authoring package, their
  lowering to a test plan in the pattern compiler, and the runner, which
  is a crate that `cf` links.
- **Rules.** The runner adds nothing to the server: no message, route,
  or configuration key. It links the server's crates and no JavaScript
  engine. It uses `save` and `instantiate` of C.11 and no branch, so it
  does not wait for M11.3. The parity harness of
  [M11.1](m11-lifecycle-and-rewrite.md) runs counterparts through this
  command and holds no second runner. The test functions are those of
  LIFE-83, and a failure is printed as LIFE-82 says.
- **Tests.** T-LIFE-24.
- **Done when.** Each rewritten pattern's counterparts are test files
  that this command runs, and a live document says how to write one.

## Gate

- Every test this lane names passes, with each setting of [Settings for proposed
  relaxations](../../../specs/compiled-row-runtime/08-labels-and-policy.md#settings-for-proposed-relaxations)
  off and on.
- The marker script lists every site built on a row of modules 17 to 23
  that has no ruling.
- The command line, the mount, the shell, and the agent harness pass the
  conformance kit, each started from the entry point it ships, and the
  inspector passes the rows of its matrix on a copy of that deployment's
  file.
- Every test this lane names of what a client is sent or may do drives
  the server's binary in its one form, and every test of a surface starts
  the entry point the surface ships (VERIFY-23).
- The server's routes, its configuration keys, and the names the space
  instance exports equal the lists in the specification (T-SHARE-12).
