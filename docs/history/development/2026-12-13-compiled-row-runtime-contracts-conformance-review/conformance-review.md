---
status: historical
created: 2026-12-13
archived: 2026-12-13
reason: "Conformance read of 2026-12-13 of the compiled row runtime implementation (branch compiled-row/v2 at 8e06454b32) against modules 13 and 17 to 24 of its specification; kept as the evidence for the specification changes and the work list that followed it."
---

# Conformance review of the compiled row runtime implementation against the replacement contracts

Subject: branch `compiled-row/v2` at commit `8e06454b32`, read against
`docs/specs/compiled-row-runtime/` modules 13 and 17 to 24 as they stood
at commit `1385f21b4f` of branch
`claude/compiled-row-runtime-cutover-contracts-a2d372`.

Method: six reviewers, each with the modules named in its section, read
an export of the implementation. Nothing was built and nothing was run.
A finding says how it was established: read along the code path, or
inferred. Paths are relative to the root of the implementation's tree
unless a section says otherwise.

Each finding has one of four classes:

- **IMPL**: the implementation does not do what the requirement says, or
  does it only in a library or a fixture that the server a deployment
  starts does not reach.
- **SILENT**: the specification is silent or ambiguous, and the finding
  says what the implementation chose.
- **SPEC**: the implementation shows the requirement to be wrong,
  contradictory, or missing a case.
- **TEST**: a test the specification names is absent or checks less than
  its text.

| Section | IMPL | SILENT | SPEC | TEST |
| --- | ---: | ---: | ---: | ---: |
| A. Connection and addresses | 10 | 8 | 4 | 9 |
| B. Reads and outcomes | 15 | 6 | 4 | 14 |
| C. Spaces and administration | 18 | 10 | 2 | 12 |
| D. Identity and delegation | 14 | 5 | 4 | 9 |
| E. Sharing and invitations | 10 | 9 | 7 | 7 |
| F. The transition and surfaces | 12 | 10 | 5 | 5 |
| All | 79 | 48 | 26 | 56 |

Three things recur across the sections. The server has three forms, and
most contracts exist in one of them only. Several contracts are complete
as libraries that only tests construct. The shell and the agent harness
adapter have no caller outside tests.

## A. Connection and compatibility (17), addresses (18)

Reviewer scope: CONN-1 to CONN-22, T-CONN-1 to T-CONN-12, ADDR-1 to ADDR-21,
T-ADDR-1 to T-ADDR-10. Paths are relative to the export root
`` unless
they start with `origin/compiled-row/v2:` (read with `git show`). Nothing was
built or run.

### Counts

| Class | Count |
| --- | --- |
| IMPL | 10 |
| SILENT | 8 |
| SPEC | 4 |
| TEST | 9 |

Finding 14 is counted under SPEC and also bears on two tests. Four of the
IMPL findings (6 to 9) are doubts, marked as such.

### Findings, ordered by consequence

#### 1. IMPL. Names, rows, and fields do not resolve on the deployed socket (ADDR-7, ADDR-8(2), ADDR-10, ADDR-14, ADDR-15, ADDR-16, ADDR-17)

- `runtime/core/server/src/resolve/mod.rs` holds a complete `Resolver`
  (names, `~root`, `~space`, rows, field paths through the lock's former
  names, the user-scope partition, existence-label checks, `bind_name`,
  `release_name`, `event_arguments`). It is constructed only in tests:
  `runtime/core/server/tests/resolve.rs:203` and
  `runtime/core/server/tests/describe_read.rs:182,253`. No file under
  `server/src` constructs it. Read end to end; the constructor search covered
  the whole export.
- What the deployed socket runs instead is `Lane::resolve`
  (`runtime/core/server/src/session/socket.rs:568-619`) and, in directory
  mode, `Live::resolve` (`runtime/core/server/src/directory/views.rs:359-444`).
  They find a space, `~root`, `~space`, an instance by identifier, and one
  export token after an instance. `Entity::Name`, a row that is not an
  instance, and any field token return not found. Read end to end.
- ADDR-17: the space instance exports no `names` view and no `name` or
  `unname` verb (`runtime/core/exec/src/space_instance/mod.rs:37-69`,
  `SPACE_VIEWS` and `SPACE_VERBS`). The `names` relation is written only
  through `Resolver::bind_name`, so no client can bind a name. Read end to end.
- ADDR-16: `Resolver::event_arguments`, which resolves a string at a declared
  reference position of an event, is called only from
  `runtime/core/server/tests/resolve.rs:557,571`. On the deployed path no
  event argument is resolved as an address. Callers found by search; the
  deployed event path was not read for another implementation of the same
  rule.
- ADDR-15 holds on the deployed socket only for the cases it can express
  (space, instance, export). The equal-bytes property for a hidden row, a
  removed row, an unbound name, and a missing field holds there only because
  all of them are never found.

#### 2. IMPL. The CONN handshake, the description, and the uniform liveness check are optional on the deployed server (CONN-3, CONN-4, CONN-7 to CONN-13)

- `Auth::provision` (`runtime/core/server/src/auth.rs:115-134`) sets
  `deployment` only when the environment variable `CF_ROW_SIGNING_SEED_FILE`
  is set. `runtime/core/server/src/main.rs` does not require it. The server
  README (`runtime/core/server/README.md:94-146`) documents only the other
  handshake. Read end to end.
- Without the variable: the socket runs a JSON text challenge and a
  `cf-auth.<nonce>.<did>.<sig>` proof (`http.rs:1785-1800`, `websocket` at
  `http.rs:1711-1775`), with no `open`, `welcome`, features, renewal, or
  `closing`; `/.well-known/cf-server` returns 404 (`session/socket.rs:56-68`);
  `/health` returns the space identifier and the installed plan hashes
  (`http.rs:1292-1320`), which CONN-4 forbids; `/api/bootstrap` returns
  `spaceId`, `instances`, and `viewers` to a request with no credential
  (`http.rs:1223-1232, 1277-1281`), which CONN-13 forbids; `/{hash}.plan` is
  served without a session (`http.rs:2219-2258`). Read end to end.
- The browser page that the tree builds uses this path:
  `runtime/row-client/demo/session.ts:54-113` fetches `/api/bootstrap` with no
  token and sends the `cf-auth.` proof. Read end to end.

#### 3. IMPL. A deployment cannot change what it offers or requires, so it cannot retire a client (CONN-7, CONN-17 `features`)

- `Sessions::set_features` (`runtime/core/server/src/session/lifecycle.rs:136-146`)
  is called only at `runtime/core/server/tests/sessions.rs:354`. On the
  deployed path the features are `SessionConfig::default()`
  (`lifecycle.rs:65-79`: offers `base`, requires `base`); `provision`
  (`auth.rs:119-134`) and `peers/host.rs:992-995` set only the authority and,
  with peer homes, the delegation policy. No configuration key, signal, or
  administrative request reaches `set_features`. Read end to end.

#### 4. IMPL. The shell's handling of `update-required` and `closing`/`features` is reached only from test pages (CONN-21)

- `bootRowShell` (`runtime/shell/src/row/update-controller.ts:57`) builds the
  `RowSession` whose `end` (`origin/compiled-row/v2:runtime/lib-shell/src/row/reload.ts:219-241`)
  fetches the newest verified build and persists unsettled events. Its only
  callers on the branch are `runtime/shell/test/row-shell-page.ts:144`,
  `row-shell-live.test.ts:149`, and `row-shell.test.ts:414`. The shell's
  product entry does not call it. Found by search of the branch.
- The other wiring, `runtime/row-client/src/boot/browser.ts:172-206`, is the
  page served by `demo/serve.ts`, whose socket is the legacy path of finding 2,
  where the server never sends `refused` or `closing`. Inferred from the demo's
  session code; the relay in `demo/serve.ts` was not read in full.
- Where it does run, the behavior matches CONN-21: `reloadForUpdate`
  (`runtime/row-client/src/boot/reload.ts:47-73`) reloads only after
  `PendingEventsStore.persist` succeeded, and otherwise lists the actions and
  waits for the person.

#### 5. IMPL. A session with a delegation chain or a narrowed scope is refused outside directory mode (CONN-8)

- `handshake` returns `refused`/`authentication` when the verified session is
  not unrestricted and the routes are not `Routes::Directory`
  (`runtime/core/server/src/session/socket.rs:157-159`). A single-space or
  multi-space deployment therefore accepts no `acts for` chain and no scope.
  Without peer homes the delegation policy is `None` (`lifecycle.rs:65-79`),
  and `verify_open` refuses every chain link in that case
  (`session/chain.rs:105-111`). Read end to end.

#### 6. IMPL (doubt). A session that does not read can be ended (CONN-18)

- `Session::deliver` cancels the session's `closed` token when a message that
  cannot be dropped does not fit after the queued deltas were invalidated
  (`runtime/core/server/src/session.rs:408-417`); the socket then sends
  `closing` with `restart` (`session/socket.rs:1010, 1026-1034`). In directory
  mode `Peer::send` cancels the peer when its outbound capacity is exceeded
  (`runtime/core/server/src/directory/routing.rs:111-123`). Read end to end.
- A task blocked in `socket.send` cannot read the client's `renew`, so a
  session that stops reading for longer than its remaining lifetime ends with
  `expired`. Inferred from the shape of `serve_session`
  (`session/socket.rs:1302-1334`).

#### 7. IMPL (doubt). The engine core's decoder rejects a refusal the server and the TypeScript codec write (CONN-2, CONN-6)

- The server writes reason byte 2 or 3 for a not-found refusal
  (`runtime/core/server/src/protocol.rs:716-722`), and so does the TypeScript
  codec (`runtime/row-client/src/protocol/codec.ts:231-233`). The engine
  core's kind 6 decoder reads that byte with `boolean`, which fails on any
  value but 0 and 1 (`runtime/core/abi/src/browser/mod.rs:386-395, 452-458`).
  Whether the host hands a not-found refusal to the core was not traced.

#### 8. IMPL (doubt). Required payloads are read by position; only the trailing list is tagged (CONN-6)

- Control messages (kinds 13 to 19) are fully tagged in both codecs
  (`runtime/core/abi/src/session.rs`, `runtime/row-client/src/protocol/session.ts`),
  and every message has a kind, a length, and a trailing tagged list that both
  decoders skip (`runtime/core/abi/src/wire.rs`, `runtime/row-client/src/protocol/binary.ts`).
  This conforms to the sentence of CONN-6.
- Inside view messages the nested blobs are extended by position, not by tag:
  `runtime/core/abi/src/browser/mod.rs:165-173, 189-199, 258-275, 307-323`.
  A field added to one of these blobs cannot be skipped by an older decoder.
  The spec does not say whether nested blobs are "messages". Read end to end.

#### 9. IMPL (doubt). `resolve` compares the authority as text (ADDR-11, ADDR-14)

- `session/socket.rs:1266-1273` accepts an address only when
  `address.authority().to_string()` equals the configured `CF_ROW_AUTHORITY`
  string. A canonical address never carries the default TLS port, so an
  operator who configures `host:443` gets not found for every address. The
  description is likewise served only when the `Host` header equals the
  configured string (`session/socket.rs:56-68`). Inferred; no test covers it.

#### 10. IMPL (minor). Two tools handle addresses outside the shared reader and writer (ADDR-13)

- `runtime/fuse/row-mount/vfs.ts:619-628` takes the last `/` segment of an
  address by string split and strips `cfrow1:` with `slice(7)`.
  `runtime/state-inspector/row/reader.ts:145-148` strips `cfrow1:` with a
  regular expression. Read at the cited lines only.

#### 11. SPEC. `closing` has no reason for a protocol error (CONN-17)

- The server sends `closing`/`authority` for a malformed message and an
  unexpected kind (`session/socket.rs:1251-1282`), for a bad or replayed
  `renew` signature (`session/lifecycle.rs:457-481`, asserted at
  `tests/sessions.rs:596-603`), and for event and designation conflicts
  (`session/socket.rs:871-876, 925, 938`). CONN-17 defines `authority` as "a
  delegation in the chain no longer holds" and tells the client not to connect
  with the same chain. The text should either add a reason for a protocol
  error or say which existing reason covers one. A second `open` gets
  `refused`/`authentication` (`socket.rs:1202-1300`), which the spec also does
  not cover.

#### 12. SPEC. The examples of ADDR-2 and ADDR-12 are not addresses under ADDR-20

- The reader accepts as a space only an ML-DSA-65 `did:peer:3zQm…` of full
  length (`runtime/core/address/src/lib.rs`, `parse_mldsa65_did`;
  `runtime/row-client/src/address/mod.ts`). The spec's examples
  (`did:peer:3zQmBakerySpace`, `did:peer:3zQmOther`) are refused; the vector
  file has a refused vector named "short peer identifier". The grammar
  `1*(unreserved / ":")` is wider than what ADDR-20 and IDENT-23 allow. The
  text should state the form of a space identifier in ADDR-2 and use valid
  examples.

#### 13. SPEC. ADDR-12 and ADDR-20 disagree about a string with no scheme in lenient mode

- ADDR-20 says the reader refuses an address with no scheme. ADDR-12 says the
  lenient mode accepts a relative reference, which has no scheme. The
  implementation refuses in strict mode and resolves against the base in
  lenient mode, so an earlier scheme-less form typed by a person is read as a
  relative reference where it parses as one. The text should say that ADDR-20's
  refusal of scheme-less input applies to the strict mode. From the vector
  file and both readers; the lenient scheme-less vectors were not re-read for
  this report.

#### 14. SPEC / TEST. No Swift decoder or reader exists (CONN-2, ADDR-13, T-CONN-1, T-ADDR-1)

- The tree has no Swift source. The plan
  (`docs/plans/compiled-row-runtime/contracts-lane.md`, C.1) says the Swift
  reader is outside this repository. CONN-2 and ADDR-13 require one in each
  language a shipped client is written in, and T-CONN-1 and T-ADDR-1 name
  Swift. Either the requirement should say the Swift decoder is tested in its
  own repository against the same files, or the tests are not met.

#### 15. SILENT. Lifetimes and the handshake deadline are constants

- CONN-10 and CONN-14 refer to the deployment's configuration. The session
  lifetime is 3,600,000 ms and the description lifetime 60,000 ms in
  `SessionConfig::default()` (`session/lifecycle.rs:65-79`), and the challenge
  deadline is 30 s in `main.rs` (`Auth::new(…, 30s, 1024)`). None can be set
  by an operator.

#### 16. SILENT. Two version identifiers are compared (CONN-5)

- The frame header `CRAB\x01` is compared on every message
  (`runtime/core/abi/src/wire.rs:51`, `Error::Version`), and the WebSocket
  subprotocol `cf-row-v1` is required for the upgrade (`http.rs:1390-1398`,
  `auth.rs` `PROTOCOL`). CONN-5 says no message carries a number that the two
  sides compare to decide compatibility. The spec does not say whether the
  framing's own magic and the subprotocol name are exempt.

#### 17. SILENT. The description's `plans` and `compiler` parts are constants

- `Deployment::description` (`session/lifecycle.rs:278-303`) always states
  format 1 and the bootstrap profile, and gives the server crate's version as
  the compiler's version. It does not derive them from the installed plans or
  the compiler. `Deployment::open` refuses an engine client with
  `update-required` against the same constants (`lifecycle.rs:344-349`), so a
  core that lists only another profile is refused even where a space's plans
  use that profile; the fixture of `t_conn_8` installs such a plan.

#### 18. SILENT. A subscription with an empty instance means "the only instance" (ADDR-6)

- `Lane::instance` (`session/socket.rs:551-565`) and the encoder
  (`protocol.rs:537-541`) accept an empty instance and use the single
  configured instance. ADDR-6 itself conforms: the root instance's identifier
  is minted from the space identity and the lineage's site
  (`runtime/core/store/src/instances/mod.rs:168-185`, `configured_instance`),
  is not the plan hash, and `t_addr_3` asserts it is unchanged by an upgrade
  (`tests/resolve.rs:397-399`). No use of a plan hash as an instance was
  found on the server path; `demo/session.ts:67-72` selects an instance by
  plan hash from the bootstrap list, then subscribes by identifier.

#### 19. SILENT. A token of a delegated or scoped session is refused for requests outside the socket (CONN-13)

- `bootstrap` and `source` accept a token only through
  `Sessions::unrestricted_principal` (`http.rs:1223-1228, 2115-2119`;
  `session/chain.rs:318-327`). CONN-13 does not say a restricted session has
  no first screen.

#### 20. SILENT. The client reports a regression only to the console (CONN-16)

- `runtime/row-client/src/host/transport.ts:439-441` calls `console.error`
  and then resubscribes as for a changed generation. `RowSession.receive`
  passes `"regression"` to `peer.discard`
  (`origin/compiled-row/v2:runtime/lib-shell/src/row/reload.ts:193-200`).
  CONN-16 says "reports it" without saying to whom.

#### 21. SILENT. TLS and the build list

- CONN-3 says the description is served over TLS; the server listens in plain
  HTTP and the README says to terminate TLS at a proxy
  (`runtime/core/server/README.md:16`).
- CONN-20, CONN-21: a new build is noticed only when the server starts
  (`http.rs:496-711`; `tests/builds_assets.rs:435-441` restarts the server to
  upgrade). "Newest" is the first entry of `builds`
  (`runtime/row-client/src/boot/reload.ts:36`); the spec does not state an
  order.

#### 22. SILENT. `welcome` limits

- `retry_window_ms` is `AdmissionConfig::default()` and `window` is the
  literal 65536 (`session/lifecycle.rs:392-401`). They match what the server
  enforces today (`session/socket.rs:786, 899`) because nothing makes either
  configurable.

#### 23. TEST. T-ADDR-3, T-ADDR-4, T-ADDR-5, T-ADDR-6, T-ADDR-9 run against the test-only resolver

- `tests/resolve.rs:212-577` call `Resolver` methods directly on a store. They
  show the library is correct and say nothing about the deployed socket
  (finding 1). The one socket test, `t_addr_10_and_7`
  (`tests/resolve.rs:655-789`), resolves an instance identifier and a missing
  identifier only.

#### 24. TEST. T-ADDR-4 has no timing comparison and misses cases

- `tests/resolve.rs:212-253` compares encoded `resolved` bytes for a hidden
  row, a missing row, a missing field, an unbound name, a missing export,
  another authority, another space, and an uppercase address. It has no
  deleted space, no space the deployment no longer holds, and no measurement
  of response time against LABEL-59.

#### 25. TEST. T-ADDR-2 is absent

- No test by that name or with that content was found: no search of tool
  sources for address handling, and no comparison of the addresses the command
  line, the mount, the inspector, the shell, and the harness print for a fixed
  set of rows.

#### 26. TEST. T-CONN-8 does not show a row client receiving rows of the same view

- `tests/builds_assets.rs:299-359`: on the server whose plan has the other
  profile, the row client is asserted only not to receive `closing`/`features`
  (lines 330-337; the comment says it is refused). The rows are shown on a
  second server with a real plan, where the engine client also receives its
  plan.

#### 27. TEST. T-CONN-11 simulates overflow; the real slow-reader test runs on the legacy socket

- `tests/sessions.rs:634` uses a one-message buffer; the client never stops
  reading, and nothing asserts that commits and other sessions are not
  delayed. `t_server_6` (`tests/resume_and_slow_session.rs:354-422`) applies
  real back-pressure and checks the `first`, but its server is built with
  `Auth::new` (line 105) and so uses the legacy handshake, not a CONN session.

#### 28. TEST. T-CONN-3 uses an in-process handle

- `tests/sessions.rs:345-383` calls `set_features` on the `Sessions` value
  (finding 3). It does not show an event sent after `closing` running once
  when the client returns with the feature. Read end to end before this
  report's last pass; line numbers from that reading.

#### 29. TEST. T-CONN-5, T-CONN-7, T-CONN-12 check less than their text

- T-CONN-5 (`tests/sessions.rs:456`): only the restart case; "no state of the
  earlier session" is `sessions.active() == 0` on a new process.
- T-CONN-7 (`tests/sessions.rs:540`): no session whose expiry is bounded by a
  delegation; "the same body whatever space it names" is checked on a
  one-space server.
- T-CONN-12 (`tests/sessions.rs:661`): holds only for a server built with
  `with_sessions`; the default configuration fails the property (finding 2).

#### 30. TEST. All T-CONN server tests run in single-space mode with a signing key

- `tests/sessions.rs` and `tests/builds_assets.rs` use `Auth::with_sessions`
  and `serve`. None runs the multi-space or directory route of
  `main.rs`.

#### 31. TEST. T-CONN-10 is split and partly a browser test that is ignored in unit runs

- `runtime/row-client/src/boot/reload.browser.test.ts:13-14` ("settles three
  gestures in Chrome across an engine update") is skipped when `unitOnly` is
  set. `runtime/shell/test/row-shell.test.ts:507` covers the storage-failure
  list. Test bodies were not read.

### Conforming where checked

- The Rust and TypeScript address readers and writers agree case by case, and
  both run all 156 vectors of `runtime/core/abi/vectors/addresses.json`,
  including the refused forms of ADDR-20 (no scheme, a member, a qualifier, a
  space written as a name, an Ed25519 space) in both modes.
- T-CONN-1 for Rust and TypeScript: `tests/protocol.rs:170-368` and
  `runtime/row-client/src/driver/vectors.test.ts:63-85` decode and re-encode
  the vectors, skip an unknown kind and unknown trailing fields, and read the
  next message.
- With a signing key: the description's parts and signature, a single-use
  nonce with a deadline, the `welcome` signature and its verification by the
  client, renewal keeping the sequence, `closing`/`restart` on shutdown,
  `closing`/`expired`, the uniform 401/403 of `/api/bootstrap`, content-addressed
  immutable assets with retention of a replaced build for the session lifetime
  plus the description lifetime.
- ADDR-21 in `runtime/shell/src/row/location.ts`.

### Requirements not reached

- CONN-1: whether the server runs a row client's and an engine client's
  messages the same way beyond plan stripping.
- CONN-12: one socket and one sequence across several processes
  (`peers/host.rs` beyond lines 945-1014).
- CONN-15: the client's resend of unsettled events with the same identifiers
  (`pending-events.ts` read only from line 300).
- CONN-22: `retention.ts` was read and matches the table for rows and content;
  how long a client keeps the description was not traced.
- ADDR-1, ADDR-3 to ADDR-5, ADDR-9: checked only through the vector file and
  the two readers.
- ADDR-18, ADDR-19: not checked (no search of log statements; forwarding only
  through `t_addr_9`).
- T-CONN-2, T-CONN-4, T-CONN-6, T-CONN-9: read once, no divergence recorded;
  T-CONN-9's second-host half (`manifest.test.ts:41`) by name only.
- T-ADDR-7, T-ADDR-8, T-ADDR-10: T-ADDR-8 through the vectors; the other two
  through `tests/resolve.rs` only.
- Command line and harness use of `resolve`
  (`runtime/cli/lib/row/client.ts`, `runtime/cf-harness/src/row-adapter/session.ts`).
- The two audit documents were not read.

## B. Interface and reads (19), invocation and outcomes (20)

Modules: `19-interface-and-reads.md` (READ-1..18, T-READ-1..8),
`20-invocation-and-outcomes.md` (CALL-1..27, T-CALL-1..14), and STORE-15..20,
STORE-65 of `06-store-and-commit.md`.

Implementation paths are relative to
`runtime/core/`
unless they start with `runtime/`. "Configured path" means the single-space and
multi-space modes (`session/socket.rs`, `queue.rs`, `exec_core.rs`). "Created
path" means the directory mode for created spaces (`server/src/directory/`).
All three are started from `server/src/main.rs`.

### Counts

| Class | Count |
| --- | --- |
| IMPL | 15 |
| SILENT | 6 |
| SPEC | 4 |
| TEST | 14 |

### Findings, ordered by consequence

#### IMPL

**I1. CALL-23, STORE-19 (wave 50 finding A): eight administration verbs on
created spaces can commit without a receipt.**
`server/src/directory/receipts.rs:203-276`, `exec/src/space_instance/admin.rs:570-611, 641-651`.
For `recover` (6), `bind` (10), `remove` (11), `forget` (12), `branch` (13),
`merge` (14), `discard` (15) and `undo` (16), `Live::settle` calls `self.admin`,
which writes the store, and afterwards writes the receipt as a separate file
with `index`. No write-ahead cursor is saved for these verbs, and the store
write carries no retry key: `write_admin` calls `admission(actor)`, which is
`admit_admin(actor, None, 0)`. Commit `3cd3115a32` fixed only `instantiate`,
whose creation key is in `Change::Create(.., operation)` inside the same write.
A stop between the store write and `index` leaves the action applied and no
record; a second sending runs `admin` again (a second branch for `branch`; a
refusal recorded for a `remove` or `merge` that took effect), and `outcome`
answers "not recorded". Server side read end to end; the effect of the second
run per verb is inferred from the verb bodies, not run.

**I2. STORE-17, CALL-22: space-instance verbs on created spaces are never
refused for age, and their receipts are never removed.**
`server/src/directory/receipts.rs:182-329`. `Live::settle` does not read
`created_at_ms`. `instantiate` is admitted with the server's time as both the
created time and now (`exec/src/space_instance/admin.rs:606`). Receipt files
`receipt-<hash>` are never deleted, and `SpaceInstance.receipts` is rebuilt
from the whole journal (`exec/src/space_instance/mod.rs`). So an event of any
age is admitted, and outcomes are kept without bound instead of for the retry
window. Read end to end.

**I3. CALL-22, STORE-65, state "Trimmed", T-CALL-7: retention is not on the
deployed path.** `store/src/binding/retention.rs:41` (`retain_and_reclaim`) and
`store/src/log/history.rs:40` (`trim_batch_log`) have no caller outside tests
(searched the export and `origin/compiled-row/v2` under `runtime`). The server
never trims, so the "Trimmed" state does not occur, outcomes are kept forever,
and `ReceiptIndex::lookup` (`server/src/exec_core.rs:2493-2535`) scans every
retained batch record on the first lookup after each start. Read; the grep is
the evidence for "no caller".

**I4. CALL-18: on created spaces a committed invitation verb can be reported
"not recorded".** `server/src/directory/receipts.rs:286-303`. For `invite`,
`withdraw` and `redeem` the invitation journal records the decision in
`core.invoke`, and the receipt file that the `outcome` query reads is written
afterwards with no cursor. After a stop in between, `outcome` answers
`NotRecorded` with `trimmed_before_ms: 0` for an event that took effect, until
the event is sent again. CALL-18 says an event created after the trimmed time
and reported as not recorded did not take effect. Read end to end.

**I5. CALL-18: the three answers of `settled` are not what the text says.**
Configured path: `trimmed_before_ms` is `now - 24 h`, a computed offset, not a
time before which records were trimmed (`server/src/exec_core.rs:2647-2649`).
Created path: `trimmed_before_ms` is the constant 0
(`server/src/directory/receipts.rs:344`), `Admitted` is never returned, and the
query is refused for delegated and bounded sessions
(`server/src/directory/routing.rs:540-559`). Read.

**I6. CALL-15, CALL-16, CALL-21: the outcome is filtered for the sender when
the handler runs and stored filtered.**
`exec/src/runtime/invocation.rs:86-178`, `server/src/exec_core.rs:2680-2780`.
`Evaluator::invoke` decides `Undisclosed`, `Withheld`, the minted list and the
handler text against the sender's clearance at run time, and that result is
what the batch log holds. `check_delivery` can only narrow it later: it has no
stored label for a result that is not a reference, so a sender who later loses
access to such a result is still shown it, and a sender who gains access still
gets `Undisclosed`. The per-target `OutcomePolicy` that separates disposition
and detail is set only by `set_outcome_policy` (`exec_core.rs:2137`), called
only from `server/tests/outcomes_query.rs:584`. Read end to end.

**I7. READ-4, READ-6, READ-7: on the configured path `describe` needs a live
subscription.** `server/src/session/socket.rs:712-764, 1095-1099`. `describe`
is refused unless the session holds a released, non-`once` subscription on the
instance, and it then queues `PatternCommand::Fetch` on the writer, which
checks live demand. A session that resolved an instance and has not subscribed,
or that only reads with `once`, is refused. READ-4 names "an instance the
session was sent or resolved"; READ-7 says the response depends on the plan and
the role only. The created path has no such condition
(`server/src/directory/routing.rs:323-329`). Read; the tests assert the refusal
(`server/tests/describe_read.rs:488-492, 574-582`).

**I8. READ-13: the `row` query is not on the deployed path.**
`server/src/describe/space.rs:98` (`read_row`) and `:145` (`row`) are methods of
`Resolver`, which is constructed only in `server/tests/describe_read.rs:182, 253`
and `server/tests/resolve.rs:203`. `SPACE_VIEWS` on created spaces has no `row`
(`server/src/directory/views.rs:28, 48-119`). A row client cannot read a row it
holds a reference to and has no view of. Read, plus grep of the branch.

**I9. READ-5: no description is ever sent.** `server/src/describe/mod.rs:271,
291, 321, 366` and `server/src/directory/views.rs:127` set `description: None`
for every export. Nothing reads a description from the plan's `debug` section.
Read end to end.

**I10. READ-6, READ-17: a `sender` is refused everything on the configured
path, and is not described `redeem` on created spaces.**
`server/src/session/socket.rs:683` drops every request from a role below
`reader`. `server/src/directory/views.rs:171` lists only `leave` to a session
that may not read, though `required_role(Redeem)` is `Sender` (`views.rs:241`).
The function that gates `describe` by role and existence in the unit test,
`Resolver::describe` (`server/src/describe/space.rs:57`), is test-only. Read.

**I11. CALL-1, CALL-2: the `event` message differs between the two deployed
paths and from the listed parts.** The configured path reads `handler` as a
`HandlerId` and requires the plan-hash extension, rejecting `invalid` without it
(`server/src/exec_core.rs:1756, 1780`). The created path reads `handler` as a
`VerbId` and rejects `invalid` when the event has an owning row, a dependency or
a session value (`server/src/directory/application/event.rs:54-60, 206-208`).
`EventMessage` has no request identifier (`server/src/protocol.rs`,
`write_outcome` sets `request: None`). `DesignateRoot` is a second write message
(`protocol.rs:430-434`, `queue/worker.rs:544-582`). The configured path accepts
a client event identifier shorter than 16 bytes (`exec_core.rs:2441-2470`
hashes any other length); the created path refuses it. Read.

**I12. CALL-6, CALL-7, CALL-14: responses and outcomes use classes the table
assigns to the other kind.** Unrecorded `rejected` responses carry `policy`,
`evidence` and `budget` (`server/src/directory/routing.rs:434-446`,
`server/src/exec_core.rs:1746`, `server/src/queue.rs:550`,
`server/src/directory/receipts.rs:278`). On created spaces a commit-check
failure after the handler ran is returned as an unrecorded `rejected`
(`server/src/directory/application/event.rs:128-129, 373-390, 433, 481, 497`),
where CALL-14 makes it a recorded `policy` refusal and CALL-8 says every
admitted event settles. `not-found` is delivered as a `Refused` receipt with
generation 0 (`exec/src/space_instance/verbs.rs:249-258`). `guard` is used for
membership rules and for unclassified administration errors (`verbs.rs:189`,
`receipts.rs:255`). Read.

**I13. CALL-8, T-CALL-9: `plan-changed` is decided by the plan hash, not by the
argument contract.** `server/src/exec_core.rs:2351-2358`,
`server/src/directory/application/event.rs` (`m.plan` unequal to the installed
hash). An event formed against the previous plan is `plan-changed` after any
upgrade, including where the new verb's event type still accepts it. Read on
both paths. See also SPEC P3.

**I14. READ-8: record fields of a verb's event type and of query parameters
are named by number, and most labels are the text `dynamic`.**
`server/src/describe/mod.rs:44-51, 309, 359, 379-381`. `Schema::field` names a
field `id.to_string()`. The lock file's names are applied only to views and
queries whose output is a direct scan. A client cannot build a form or a tool
schema with the author's argument names from `described`. Read end to end.

**I15. CALL-14: both clients turn an unknown reason class into `unavailable`.**
`abi/src/browser/outcome.rs:181-182`, `runtime/row-client/src/protocol/outcome.ts:246`.
The text says a class the client does not know is shown as a refusal with no
detail. `unavailable` has a stated meaning (state of another server not
confirmed in time) and its own exit status, 29
(`runtime/cli/lib/row/exit-codes.ts:22`). `abi/tests/outcomes.rs:101-113`
asserts the mapping. Read.

#### SPEC

**P1. READ-18 contradicts LIFE-68 and T-LIFE-22.** READ-18 says no online
message reads an earlier position or the batch log.
`13-lifecycle-and-migration.md:463-464` defines the views `history` and
`branches`, and T-LIFE-22 (`:705-710`) has an owner subscribe on a branch made
at an earlier position. The implementation follows LIFE-68
(`server/src/directory/views.rs:784-810`; `undo` scans the batch log for the
sender's event). READ-18 should except the owner's `history` and `branches`
views, reads on a branch, and `undo`.

**P2. T-CALL-1, last sentence, contradicts CALL-13.** A committed outcome
carries the space position (`positions.space`), which advances with other
principals' batches, so its bytes differ between two runs in which another
principal sent a different number of events. The test text should restrict the
claim to callers who may not see the space partition's position, or leave the
positions out of the comparison.

**P3. CALL-2 lists no plan hash, and nothing says how `plan-changed` is
decided.** CALL-2 says an invocation carries "these parts and no others".
T-CALL-9 says an event sent before an upgrade runs under the new plan where the
argument contract still accepts it. The server cannot tell which plan the
client encoded against without being told. Either CALL-2 lists the hash of the
plan the event was formed against and CALL-8 states the comparison, or the text
states that the arguments are decoded against the current plan and
`plan-changed` is the outcome of a failed decode after an upgrade.

**P4. CALL-14 has no class for a caller whose role does not admit the verb.**
CALL-6 lists the admission checks and does not include the role. The table
gives `policy` only as a recorded refusal of a commit check. The
implementation answers `rejected: policy` on created spaces
(`server/src/directory/routing.rs:434-446`) and `rejected: not-found` on the
configured path (`server/src/session/socket.rs:887-919`). The text should say
which, and whether it is recorded.

#### SILENT

**S1. Retry window.** Fixed at 24 hours in code, not configuration:
`store/src/events/mod.rs:57`, `server/src/queue/worker.rs:350`,
`server/src/session/lifecycle.rs:396`.

**S2. READ-16 (RULING-PENDING).** A listing whose query skips unreadable rows
is sent position 0 on every `first` and `frame`, and its resume positions are
discarded (`server/src/describe/delivery.rs:79, 108-114`). A subscription to
such a listing cannot resume from positions, and a client cannot wait on it for
a position named in an outcome. The proposal says a position is visible at the
label of the writes that advance it; the built rule sends none.

**S3. Created time in the future.** `RetryCache::admit` accepts it and records
`created + window` as the retry limit (`store/src/events/mod.rs`, about lines
470-530), so a client whose clock is far ahead keeps its record past the
window once retention runs.

**S4. A reader's write.** On the configured path it gets `rejected: not-found`
(`server/src/session/socket.rs:887-919`), the same as a missing target.

**S5. Callability of space-instance verbs.** Every verb the role permits is
described `AtCommit`, never `Meets` (`server/src/directory/views.rs:222`).

**S6. STORE-16 and the command line.** `cf call` reuses a pending journal entry
whose arguments are equal (`runtime/cli/lib/row/operations.ts:227-233`), so the
same command run twice while the first is unsettled is one action. Inferred
from those lines; the function was not read in full.

#### TEST

All named tests below run the configured single-space path. None sends an
application event or an `outcome` query to a created space.

**T1. T-READ-1.** `server/tests/describe_read.rs:485` subscribes, then
describes, then sends an event, and compares its rows with an engine client's.
It resolves nothing, and its first assertion is that `describe` before a
subscription is refused. `row` is checked at `:246` through the test-only
`Resolver`, not on a socket.

**T2. T-READ-2.** `describe_read.rs:166` checks callability per role through
the test-only `Resolver::describe`. No event is sent per role, so "matches
whether an event from that principal is admitted" is not checked. In the wire
test (`:555`) the "unauthorized" case is a session with no subscription.

**T3. T-READ-3.** `describe_read.rs:587` checks the batch position and one
relation's row count. It does not check the event table or the count of
materialized derived rows, keeps subscription 1 open throughout, and compares
`described` across iterations in one world, not across two worlds.

**T4. T-READ-5.** `describe_read.rs:690` covers one pattern list. No view of
the space instance is covered.

**T5. T-READ-6.** `describe_read.rs:533-550` covers resuming after a
disconnect. Revocation giving a `refusal` and overflow giving a `first` are not
in a test of this name.

**T6. T-READ-7.** `describe_read.rs:722` sends only `subscribe` with `once`,
with text in the instance and parameter fields. Other message kinds, an earlier
position, and another principal's event identifier are not sent.

**T7. T-READ-8.** `describe_read.rs:744` checks that two plans with different
`debug` diagnostics hash equal. Nothing is saved, `described` is not read, and
no instance is checked for an upgrade.

**T8. T-CALL-1.** `server/tests/source.rs:3012` uses one kind of client. Equal
outcomes across a browser, a row client and the setup tool, and the
other-principal sentence, are not checked.

**T9. T-CALL-4.** `server/tests/outcomes_query.rs:393` runs an ordinary verb,
stops the server, rewrites labels in the store, and expects `Undisclosed` on
lookup. No verb branches on an unreadable row, there are not two worlds, no
viewer reads the writes, and the command line's status is not checked.

**T10. T-CALL-5.** `outcomes_query.rs:552` reaches `Withheld` and `Undisclosed`
by revoking grants of an `OutcomePolicy` that only this test installs. The two
worlds for a minted row are absent.

**T11. T-CALL-7.** `outcomes_query.rs:661` calls `retain_and_reclaim` directly
and then changes the event's created time to make it old. The last sentence (an
event created after the trimmed time and reported not recorded wrote no row) is
not checked.

**T12. T-CALL-9.** `outcomes_query.rs:716-726` sends a forged plan hash. No
upgrade is queued, and the arm in which the event runs under the new plan is
absent.

**T13. T-CALL-2, T-CALL-13.** `outcomes_query.rs:763` kills the process at one
point (after the sync, before the send, with one event queued). Kills after
admission and after the run, and a client restarted from its journal, are not
in a test of these names.

**T14. T-CALL-10, T-CALL-11, T-CALL-12, T-CALL-14.** No test in the export
carries these names (searched `.rs` and `.ts` for `t_call_1[0124]` and
`T-CALL-1[0124]`). Not searched for under other modules' names.

### Conforming points checked

- STORE-15, CALL-20: the retry key is (principal, target, identifier) on the
  configured path and for application events on created spaces; another
  principal's query gets the bytes of an unknown identifier
  (`outcomes_query.rs:318-344`).
- STORE-19: the outcome is written in the batch transaction on the configured
  path (`store/src/sequencer/commit.rs`) and for application events on created
  spaces (`server/src/directory/application/event.rs:771-825`). `grant`,
  `revoke`, `leave` and `delete` hold receipt, nonce and change in one journal
  record.
- CALL-13: no ingress identifier or batch number in the encoding.
- CALL-14: the classes are a closed enum; no free text reaches a caller except
  the handler's `throw` text, which the table allows.
- CALL-16, command line: status 10 and a message for `Undisclosed`
  (`runtime/cli/lib/row/exit-codes.ts:33, 64`).
- CALL-22: the welcome states the retry window.
- READ-10, READ-11, READ-12: a `once` read leaves no subscription; a projection
  naming a field the view does not export is refused; a row client's `first`
  names the plan hash and carries no plan.

### Not reached

- READ-1 to READ-3 (addresses and resolve), READ-9 (the harness's tools),
  READ-14 beyond resume (revocation, overflow).
- LABEL-96 (who may receive a plan) as a condition of READ-6.
- CALL-3, CALL-4 (how an argument marks an address or an identifier), CALL-10
  beyond the journal's existence, CALL-12 (minted identifiers entering the
  nameable set, seen only as `grant_names` on the query path), CALL-19
  (PLAN-79), CALL-24 to CALL-27, the agent, reviewed-action and worker callers.
- STORE-18 (the count of retry-index seeks), STORE-20.
- `save` and `create`: only the retry lookup `saved_receipt` was seen; the
  crash windows of `directory/source.rs` and `directory/create.rs` were not
  traced.
- The recovery of `grant`, `revoke`, `leave`, `delete` after a stop
  (`receipts.rs:95-144`) was read but not checked case by case.
- Tests named `t_call_17`, `t_call_18`, `t_call_23`, the `t_call_8` tests
  outside `outcomes_query.rs`, `space_admin_wire.rs`, the row-client
  conformance suite and the harness adapter's tests were not read.

## C. Spaces and membership (21), administration (13)

Scope: `21-spaces-and-membership.md` (SPACE-1 to SPACE-25, T-SPACE-1 to
T-SPACE-12) and "Administration" in `13-lifecycle-and-migration.md` (LIFE-63
to LIFE-75, T-LIFE-16 to T-LIFE-22), against the export of `compiled-row/v2`
at `8e06454b32`. Paths are relative to `runtime/core/` in the export unless
they start with `runtime/`. Files outside the export were read with
`git show origin/compiled-row/v2:<path>` and are marked "(branch)".

| Class | Count |
| --- | --- |
| IMPL | 18 |
| SILENT | 10 |
| SPEC | 2 |
| TEST | 12 |

The stock binary has three forms, chosen in `server/src/main.rs` and
`server/src/http.rs:828-846`: one configured space, several configured
spaces, and the directory form that accepts a signed `create`. Most of
module 21 is built only in the directory form. Where a finding says "directory
form", the other two forms do not have the feature at all (finding I1).

### Findings, ordered by consequence

#### IMPL

**I1. SPACE-4, SPACE-14, SPACE-15. Two of the three deployed forms take
spaces and roles from configuration.** `server/src/main.rs:38,46,171-174`
reads `principals` and `pattern_owners`; `server/src/auth.rs:85,137-160`
turns them into `SpaceRoles` (every configured principal a writer, the
`pattern_owners` entry the owner); `server/src/config.rs:197-218,303-306`
registers the configured spaces and a home for every configured principal;
`server/src/http.rs:773-778` builds the single-space roles the same way.
`exec/src/roles.rs:70-82` returns the configured role whenever the member
relation is empty, and nothing in these forms populates the relation or
makes a `~space` instance. Other readers of the configured roles:
`exec_core.rs:307`, `source.rs:109`, `exec_core/install.rs:234`,
`exec_core/roots.rs:98`, `runtime/browser.rs:272`. Read end to end.

**I2. SPACE-11, SPACE-15, T-SPACE-4. A configured allow-list decides who may
open a session, in every form.** `server/src/main.rs:168-170` refuses to
start without `principals`; `server/src/auth.rs:230` and
`server/src/session/lifecycle.rs:331-336` refuse a session whose principal
is not in that list. In the directory form a principal outside the list
cannot connect, so it cannot hold a role through `everyone`, redeem an
invitation, or send `create`. This is a second place that reads
configuration to decide what a principal may do. Read end to end.

**I3. SPACE-17, SPACE-18, SPACE-20, SPACE-25. An operator route removes a
member with no session, no evidence, and no change record.**
`server/src/peers/host.rs:1257-1260,1367-1437`: `DELETE
/exports/{space}/members/{did}` on the operator's Unix socket calls
`store.set_member(.., None)` directly. `server/tests/stock_two_servers.rs:405`
exercises it on the stock server. The handler was read; that it reaches a
space made by `create` is inferred from the shared store path.

**I4. SPACE-4, LIFE-75. No client creates a space.** The only senders of
`create` on the branch are tests and `runtime/row-client/conformance/matrix.ts`
(branch; `git grep` for `kind: "create"` and `genesisSigningBytes`). The
command line (`runtime/cli/commands/row.ts`, branch) has `resolve`,
`describe`, `read`, `call`, `save`, `source`, `journal` and no `create`. The
shell and the transition tool (`runtime/transition/src`) do not send it
either. Found by search, not by reading every client file.

**I5. SPACE-25, LIFE-75. Reviewed verbs cannot be confirmed from the command
line, and the shell's review function has no caller.** `cf row call` sends
no evidence (`runtime/cli/lib/row/operations.ts:244-255`), and
`runtime/cli/lib/row/live-admin.test.ts:350-358` asserts that a revocation
from the command line is refused with class `evidence`. The shell's
`reviewSpace` (`runtime/lib-shell/src/row/device-identity.ts:224`, branch)
is called only from `runtime/shell/test/row-shell.test.ts`. So `grant`,
`revoke`, `delete`, `invite`, and `recover` are reachable only from test
code. Command line read end to end; shell by search.

**I6. LIFE-64, LIFE-67, LIFE-70, LIFE-75. The command line's `save` sends no
condition, and several commands are missing.**
`runtime/cli/lib/row/operations.ts:336-375`: `save` sends neither a revision
nor "no plan"; `--check` sends a random `expectedPlanHash` and treats the
resulting mismatch as a successful check, so it prints no changes and no
upgrade refusal. There is no option that names a branch, no command that
follows a subscription, and none that finds an outcome. Read end to end.

**I7. LIFE-64, LIFE-65. The wire accepts a plan hash as a save's condition.**
`server/src/directory/source.rs:393-402` maps `Condition::ExpectedPlan(hash)`
(`abi/src/administration.rs:14`) to a condition that passes when the present
plan has that hash. `server/tests/space_admin_wire.rs:170-178` shows it
admitting a save at revision 2, after a comment-only save, and raising the
revision to 3. LIFE-64 exists to refuse that case. Read end to end.

**I8. SPACE-5, LIFE-69. A root lineage must be a plan the operator
configured, and `instantiate` with `root` is always refused.**
`server/src/directory/create.rs:745-759` refuses a `create` whose root
lineage is not the lineage of exactly one plan listed in `creation.json`;
`767-784` installs that plan and makes the root instance during `create`.
`exec/src/space_instance/admin.rs:1210-1216` then refuses every later
`instantiate(root = true)` with `guard`. `server/tests/spaces_directory.rs:750`
asserts the first half. Read end to end.

**I9. LIFE-69, LIFE-23. `merge` is refused for a branch that holds
application events, and reports no per-event outcome.**
`server/src/directory/admin.rs:181-188` returns `policy` when the branch
image has application events; only rehearsal saves and removals replay
(`193-209`). A merge in which any replayed input is refused returns `guard`
after the other inputs have committed and the branch is gone (`213-215`).
`server/tests/space_admin_wire.rs:1133-1143` asserts the refusal. Read end to
end.

**I10. LIFE-69 (LIFE-18, LIFE-24). `undo`, `recover`, and `merge` return
unit.** `server/src/directory/admin.rs:130-133,216,227,231`: the reports that
`exec/src/space_instance/admin.rs` computes (restored rows, the new batch,
per-input outcomes) are dropped, and the verbs' result types in
`server/src/directory/views.rs:207-211` are unit. Read end to end.

**I11. LIFE-70. Only an owner may name a branch, and only `remove` among the
space instance's verbs runs on one.** `server/src/directory/routing.rs:287,584-593`
admits a branch-scoped message only from an owner;
`server/src/directory/admin.rs:75-81` refuses every space-instance verb on a
branch except `remove` with class `policy`. Read end to end.

**I12. LIFE-69. `forget` removes nothing from the store.**
`exec/src/space_instance/admin.rs:1418-1427` appends a journal marker; the
plans and bundles stay in the file. The "no instance exists" test covers
only instances made by `instantiate` or adopted as roots. Read end to end.

**I13. LIFE-69. `bind` and `instantiate` accept only scalar values, with no
label and no reference, and `bind` works only on an input that already has a
binding.** `server/src/directory/admin.rs:40-58` (`binding()`);
`exec/src/space_instance/admin.rs:1308-1312` with
`store/src/instances/mod.rs:337-348`, where `rebind` is an `UPDATE` that
fails with "Unknown instance input" when no row exists. Read end to end.

**I14. CALL-8 through LIFE-69. Receipts for `recover` and handlers 10 to 16
are written after the action, with no record written before it.**
`server/src/directory/receipts.rs:203-276`. A stop between the action and
the receipt makes a redelivery run the verb again, or record a refusal for a
verb that committed. Only `instantiate` carries its event identifier into
the action. Inferred from the order of writes; not reproduced.

**I15. LIFE-67. A check returns no compile diagnostics when the compile
succeeds.** `server/src/directory/source.rs:425`; the reply for a check is
also shaped as `Refused` with a report when an install would be admitted
(`438-446`). Read end to end.

**I16. LIFE-68. `instances` never reports an owning row and omits instances
that rows own.** `exec/src/space_instance/admin.rs:400-415` lists only
instances made by `instantiate` or adopted as roots, with `owning_row: None`.
That row-owned instances exist elsewhere in the store is inferred.

**I17. SPACE-16. `me` is refused to a `sender`.**
`server/src/directory/views.rs:153,556-561`. The sender role is
ruling-pending and off by default. Read end to end.

**I18. LIFE-62 (adjacent). The directory form's `source` reply carries an
empty `history`.** `server/src/directory/source.rs:184-187`. What `history`
means on the wire was not confirmed in `server/src/source/wire.rs`. Inferred.

#### SILENT

**S1. SPACE-20, SPACE-25.** The change record, the nonce's consumption, and
the relation's write are a journal append in a sidecar file
(`<store>.space`, `<store>.members`) followed by a store write, with a redo
on open (`exec/src/space_instance/mod.rs:229-244,167-178`;
`admin.rs:621-639`). They are not one SQLite transaction, and they are not
in the space's SQLite file, so a backup taken through SQLite's backup
interface (SERVER-46) does not contain them.

**S2. SPACE-25.** A nonce is issued only to an owner
(`server/src/directory/routing.rs:294-299`), lapses after a fixed 60 s
(`server/src/directory/review.rs:21`), is a durable journal record when
issued, and is never pruned after it lapses
(`exec/src/space_instance/evidence.rs:189-234`).

**S3. SPACE-1, SPACE-2.** A home space is one whose identifier equals its
first owner's (`exec/src/space_instance/mod.rs:141`). The genesis signature
is verified and then discarded; the journal keeps the fields and the
directory a digest (`exec/src/space_instance/journal.rs:73-90`;
`server/src/directory/create.rs:699,806-812`).

**S4. SPACE-5.** The creation limit is a map from principal to a count in
`creation.json`; a principal absent from the map may create nothing; the
count is of that principal's active spaces and is released by `delete`
(`server/src/directory/create.rs:33-46,704-715,676-680`).

**S5. SPACE-7.** Simultaneous creates wait on a lock, and any internal error
in `create` is answered `Busy{1000}` (`server/src/directory/routing.rs:194-197`).

**S6. LIFE-66.** The client event identifier on a save is optional; without
one the retry key is local to the session
(`server/src/directory/source.rs:225-226`), so a save without an identifier
is not idempotent across sessions.

**S7. LIFE-21, LIFE-68.** A branch at an earlier position uses the lineage
versions of the moment the branch was made, not of the base position
(`server/src/directory/branch.rs:42-74`; `views.rs:759-783`).

**S8. LIFE-69 `undo`.** The wire takes an optional `sender` argument; only a
batch of one event can be undone (`exec/src/space_instance/admin.rs:1666`);
the verb needs `writer`, and undoing another sender's event needs `owner`
(`server/src/directory/admin.rs:218-227`).

**S9. SPACE-16.** A `changes` row for a redemption does not carry the
invitation's identifier (`server/src/directory/views.rs:465-473`).

**S10. SPACE-19, IDENT-15.** A session with an `acts-for` link cannot send
`leave` (`server/src/directory/routing.rs:97-108`).

#### SPEC

**P1. SPACE-20, T-SPACE-8.** T-SPACE-8 requires the member relation and
`changes` to equal their later state after "a restore of a backup taken
before them", while SPACE-20 and the interface note place the relation in
the store's monotone plane. A file restored from before the changes cannot
hold them. The text should say where the relation's later state comes from
on a restore (the restore journal of SERVER-48 and SERVER-49, or a file the
backup excludes) and which files a backup of a space contains. The
implementation's answer is S1; its test passes because it restores one file
(T5).

**P2. T-SPACE-1.** "The refusals of the last case and of a principal with no
role are equal bytes" does not say what the principal with no role sends.
The test compares a second principal sending the existing genesis with the
owner sending a different genesis for the same identifier
(`server/tests/spaces_directory.rs:74-84`). The text should name the two
requests.

#### TEST

No test or catalog file cites `T-SPACE-n` or `T-LIFE-16` to `T-LIFE-22` by
identifier, and `floors/catalog-assignments.txt` lists none of them (T12).
The findings below matched tests to requirements by name and content.

**T1. T-SPACE-3.** The per-role table is asserted against `admits_message`
(`exec/tests/space_instance.rs:167-193`; function at
`exec/src/space_instance/views.rs:35`), which no server code calls. The
served path decides with `required_role` and `Peer::permits`. No test sends
each message kind for each role to a server. "It still writes" after `leave`
is checked as a role value, not a write (`space_instance.rs:237`).

**T2. T-SPACE-4.** `exec/tests/space_instance.rs:268-283` checks three
arbitrary principals at the core, where no configuration exists. The
operator's principal and a principal that configuration names are not
exercised at a server, and every directory test lists all its principals in
`Auth::new` (`server/tests/support/directory.rs:52-57`), which is the
allow-list of I2.

**T3. T-SPACE-5.** In `space_instance.rs:285-307` the second owner grants a
role; it does not save a pattern, run a recovery, or remove another issuer's
statement. The two `leave` events are two serial calls, not one batch.

**T4. T-SPACE-6.** `server/tests/spaces_directory.rs:303-321` builds the
"queued" event before the revocation and sends it after, so it is refused at
admission with `not-found`, not at commit. That later batches send the
reader nothing is not asserted.

**T5. T-SPACE-8.** `exec/tests/space_instance.rs:460-469`: the "recovery" is
a read of the state at batch 0 (`rebuild_at_batch` inside a read
transaction), not a `recover`; the "restore" copies back only the main store
file and leaves both sidecar journals from after the changes.

**T6. T-SPACE-11.** `server/tests/two_servers.rs:526-533,1442-1457`: the
role is removed by `store.set_member(.., None)` in a harness process, not by
`revoke` on a served space.

**T7. T-SPACE-12.** The clauses about the command line (a `grant` confirmed
at the prompt commits and records `terminal`; input closed sends no event)
have no test, and I5 shows the command line cannot do either. The
`terminal` surface in `space_instance.rs:132,393` comes from the fixture's
signer.

**T8. T-LIFE-16.** "The two saves in one batch commit one, in either order"
is asserted through `SpaceInstance::save_batch`
(`exec/tests/space_admin.rs:988-1046`; function at
`exec/src/space_instance/admin.rs:821`), which the server does not call. The
wire test sends the saves one after another.

**T9. T-LIFE-17.** The compile count is not read from the compile pool. The
core test passes a compile closure that panics
(`exec/tests/space_admin.rs:517`); the wire test resends with invalid source
and compares replies (`server/tests/space_admin_wire.rs:161-169`).

**T10. T-LIFE-18.** The core test's diagnostics are the fixture's own
(`["compiled"]`, `exec/tests/space_admin.rs:545`). The wire test asserts
only that the check's refusal is absent (`space_admin_wire.rs:131-135`), so
I15 is not caught.

**T11. T-LIFE-22.** That a branch event sends no effect is asserted only at
the core, after a merge (`exec/tests/space_admin.rs:983-984`). The wire test
does not check effects, that the main line's revision is unchanged after a
save on a branch, or that a `reader` is refused `history` and `branches`.

**T12. Catalog.** See the note at the top of this section. T-LIFE-21's
sweep ("every message kind is sent with an address of a field and a value")
was not found under any name; the mount's half has tests in
`runtime/fuse/row-mount/row-mount.test.ts:348-562`, which were not read
beyond their titles.

### Conforming as read

These were followed from the wire to the store in the directory form and
gave no finding: `create` admission, durable order, idempotence, and the
removal of an unpublished store after a crash; the tombstone; the greater of
the own and `everyone` entries; refusal of `everyone` as `owner`; the
last-owner and home-space guards; `delete`; each field check of review
evidence and the canonical argument bytes; no nonce for an `acts-for`
session; the role read on each request; a subscription ended in the frame of
the batch that lowered the role; a condition's `guard` refusal with the
present revision; a claim tested before any event; a retried save answered
before compiling; the revision's high-water mark kept across `forget`.
Application subscriptions and events on a branch are now served
(`server/src/directory/application/`), so the wave 50 audit's P1 is closed,
apart from I9 and I11.

### Not reached

- SPACE-3, SPACE-8, SPACE-12, SPACE-21, SPACE-23: not read against code.
- SPACE-24 and T-SPACE-10: only the test was read; the route list was not
  compared with the server's routes.
- LIFE-63: recompilation raising the revision was seen only in
  `exec/tests/space_admin.rs:607-610`; `exec/src/upgrade/succession` not read.
- LIFE-71: no tool that upgrades a lineage across spaces was looked for.
- LIFE-72: only the core test was read; the wire `source` is by plan hash.
- LIFE-73 and T-LIFE-21: the mount (`runtime/fuse/row-mount/vfs.ts`) was
  searched, not read; it rejects writes to anything but a verb and maps
  refusals to errors. The message-kind sweep was not found.
- LIFE-74: `runtime/state-inspector/row/reader.ts` reads members, changes,
  invitations, branches, delegations, revocations, and revisions; it was
  searched, not read, and names were not seen.
- LIFE-75: exit statuses (`runtime/cli/lib/row/exit-codes.ts`) and the
  canonical form of printed addresses were not checked.
- The shell's source under `runtime/shell/src` was searched for callers
  only.
- Invitations, delegations, and names on the space instance belong to other
  modules and were read only where they share code with this one.
- Whether the transition tool makes spaces by `create` (LIFE-77) was checked
  by search only: it does not send `create`.
- The single-space and multi-space forms' own tests were not read.

## D. Identity and delegation (22)

Modules: `22-identity-and-delegation.md` (IDENT-1 to IDENT-23, T-IDENT-1 to
T-IDENT-13), SERVER-13 to SERVER-15 in `11-server-host.md`, CLIENT-65 in
`09-client-and-rendering.md`.

The hybrid identity specification was read from
`hybrid-identity.md`.
`origin/compiled-row/v2` has no `docs/specs/hybrid-identity.md`.

Paths below are relative to
`` unless
they begin with `/`. "Read" means the code path was read end to end from the
socket or the operator endpoint to where the decision is made. "Inferred" means
the conclusion rests on a search or on part of the path.

### Counts

| Class | Count |
| --- | --- |
| 1 IMPL | 14 |
| 2 SILENT | 5 |
| 3 SPEC | 4 |
| 4 TEST | 9 |

### Findings, ordered by consequence

#### 1. IMPL — IDENT-13, IDENT-16: an `acts-for` session runs as the first issuer

`runtime/core/server/src/session/socket.rs:167-171` builds
`SpaceSession { principal: verified.access_principal(), .. }`, and
`access_principal()` is the first issuer of the chain. Every later decision
uses that value as the actor: `directory/routing.rs:187` (space verbs),
`directory/application/event.rs:49` (application events), and
`directory/application/mod.rs:95-273`, where the user-scope partition and
`BrowserSession { principal }` for label evaluation come from `actor`. The
agent's identifier is used only for `Welcome.principal`, for the token check
(`session/socket.rs:640-650`), and in the side file of finding 2. So an
agent's event runs with the issuer as the acting principal, its writes carry
the issuer's integrity, and a field that requires the issuer's authorship
accepts the write. This is the alternative the specification lists as not
taken ("The issuer's, bounded by the scope"). Read.

#### 2. IMPL — IDENT-16: the record of whom an agent acted for is a side file nothing reads

`runtime/core/server/src/directory/receipts.rs:67-88` writes
`{position, issuer, principal, delegations}` as JSON to
`<receipt>.provenance` beside the receipt file. No code in `server/src`,
`exec/src`, `abi/src`, `row-client/src`, `cli/lib/row`, or the harness adapter
reads it (searched for `provenance`). It is not stored with the event, is not
readable where the event's record is, and no policy can require it. Read for
the write; inferred for the absence of a reader.

#### 3. IMPL — SERVER-15, IDENT-19, IDENT-20: a deployed server refuses every chain unless the operator lists the issuer in `peer_homes`

`SessionConfig.delegations` defaults to `None`
(`runtime/core/server/src/session/lifecycle.rs:55,69`), and
`chain::verify_open` refuses each link when the policy is `None`
(`session/chain.rs:102-112`). The policy is set in one place,
`peers/host.rs:996-1002`, inside `Node::start`, only when `homes` is not
empty. `Node::start` runs only when peers are configured
(`server/src/main.rs:196-204`) and requires a signing seed file and a
non-empty `known_peers` with pair secrets. An issuer that is not in
`peer_homes` gets `None` from `Homes::revoked`, which `Policy::revoked`
treats as revoked (`session/chain.rs:35-39`). A single server with no peer
therefore accepts no device, profile, or agent session, and "a delegation is
valid without being recorded anywhere" holds only for issuers an operator
wrote into the configuration. The implementers' own live test adds a peer
entry that names no real peer to reach this path
(`runtime/cf-harness/src/row-adapter/live-delegation.test.ts`). Read.

#### 4. IMPL — IDENT-18, IDENT-19: no `revoke-delegation` or `record-delegation` verb, no `delegations` view, and revocations are not in the home space

The space instance has 16 verbs, `grant` to `recover`
(`runtime/core/exec/src/space_instance/mod.rs:52-69`,
`space_instance/evidence.rs:20-37`); neither delegation verb exists, and no
view named `delegations` exists (search of `exec/src`, `server/src`,
`abi/src`). Revocations are kept per issuer in a JSON array file named by the
operator in `peer_homes[].journal`, rewritten whole on each record
(`runtime/core/server/src/peers/host.rs:307-413`). They are outside the
store, outside the monotone plane, and outside the space's backup. The only
entry a deployed server has is `POST /peers/{peer}/revocations/{generation}`
on the operator's private Unix socket (`peers/host.rs:1349-1364`), which
calls `proof.verify(&[], now(), |_| true)`: an empty chain, so only a
revocation signed by the issuer's own key passes. A device session cannot
revoke, although `Revocation::verify` in the library accepts a
represents-only chain. `Sessions::revoke`
(`session/lifecycle.rs:153-161`) and `Verified::revoke`
(`session/chain.rs:298-305`) have no caller outside tests. A person has no
list of devices and agents. Read.

#### 5. IMPL — IDENT-8: the accepted lifetime is a constant of 10 seconds for both kinds

`peers/host.rs:60` defines `LEASE_MS = 10_000`, the revocation lease, and
`peers/host.rs:997-1001` uses it for `represents_ms` and `acts_for_ms`.
`Policy::accepts` (`session/chain.rs:41-48`) refuses a link whose
`expires - not_before` is larger. No configuration field sets either cap
(`server/src/config.rs`, `PeerConfig`). A device delegation that lasts
longer than ten seconds is refused by a deployed server; the shell tests
issue device links with `Date.now() + 10000`
(`runtime/shell/test/row-shell-page.ts:152`,
`runtime/shell/test/row-shell-live.test.ts:68`). Read.

#### 6. IMPL — CLIENT-65: the verifier of a gesture's evidence is not reachable from the deployed server

The field list of CLIENT-65 is verified by `trusted::commit` in
`runtime/core/kernel/src/trusted.rs` (about line 157). No code in
`server/src` or `exec/src` calls it; its only caller is the native binding
`runtime/row-client/src/trusted/native/lib.rs`, used by the row client's
integration fixture. The deployed server declines every pattern event that
carries evidence: `server/src/exec_core.rs:690-692` on the queue path and
`directory/application/event.rs:260` on the directory path. Only space
reviews (`cf-space-review/v1`,
`exec/src/space_instance/evidence.rs`) and install-pattern evidence
(`exec/src/label_test/gesture.rs`) are verified on a deployed path. A
reviewed action of a pattern cannot commit. Read for the two decline sites;
inferred (search) for the absence of a caller.

#### 7. IMPL — IDENT-2, IDENT-11: a session opens only for a principal in the static `principals` list

`Deployment::open` refuses unless
`role(verified.access_principal(), auth.signers())` is `Some`
(`session/lifecycle.rs:332-336`); `auth.signers()` is
`SpaceRoles::provisioned(allowed)` built from the configuration's
`principals` (`server/src/auth.rs:81-86`, `main.rs:163-170`,
`exec/src/roles.rs:70-82`). A profile made by a client, with a new key, is
not in that list, so the person cannot open a session as it until an
operator edits the configuration. The same holds for any person a space
admits by a grant or an invitation but the operator has not listed. The
live profile test lists the profile's identifier in `Auth::new`
(`runtime/core/server/tests/delegations.rs`, live tests from line 610).
Read.

#### 8. IMPL — IDENT-10, IDENT-19, IDENT-22: the device flow exists as a library with no shipped caller, and the other shipped clients sign as the person

`DeviceIdentity` (branch file `runtime/lib-shell/src/row/device-identity.ts`,
not in the export) issues a device link, stores the device seed and the
signed link under `cf.row.device.v1`, and takes the root key from a
`RootPrompt` callback and the home-space recording from a `RecordStatement`
callback. `bootRowShell` (`runtime/shell/src/row/update-controller.ts:57`)
has no caller outside `runtime/shell/test/row-shell-page.ts`, where the
prompt returns a seed from the test driver and `record` is the test's
`recordLink`. There is no passkey, recovery phrase, or key file prompt, and
no client code that sends `record-delegation` to a server (the server has no
such verb, finding 4). The CLI reads a 32-byte seed file and opens each
session with that key and no chain
(`runtime/cli/lib/row/client.ts:31-44,151-197`), and the row client's own
transport sends `chain: []` with the principal's key
(`runtime/row-client/src/host/transport.ts:135-141`). For those clients the
person's root key is in storage and signs every session. Read for the files
named; inferred (search) for the absence of other callers.

#### 9. IMPL — IDENT-4, CLIENT-65: on a single-space or multi-space route, evidence is verified against the person's key

`Session::new` sets the signing key to the acting principal
(`runtime/core/server/src/session.rs:152-159`). `Session::authenticated`,
which takes a separate signing key, is private and is called by `new` and by
the unit test `ident_4_client_65_only_the_authenticated_device_signs_a_represented_gesture`
(`session.rs:455-480`). A device session on those routes signs a space
review with the device key and the server verifies it against the person's
key, so the review fails. The result is a refusal, not an acceptance of a
wrong key. The directory route passes the session's signing key
(`session/socket.rs:167-171`) and verifies with it
(`exec/src/space_instance/evidence.rs`). Read.

#### 10. IMPL — IDENT-8, IDENT-20: a statement is tested against the server's clock when the request is handled, not against the event's time

`Sessions::principal` and `Lease::live` call `session.live(now())`
(`session/lifecycle.rs:172,445-454`), and `Peer::access`
(`directory/routing.rs:76-88`) uses that. The event's time is a separate
value, the clock floored to the second
(`directory/application/event.rs:80`). `Verified::event`
(`session/chain.rs:248-287`), which takes a time and returns class `policy`,
has no caller in `server/src`. On the directory route an event is handled
when it arrives, so there is one check per event and no second check in
batch order before commit. Read for the directory route; the queue route of
a single-space server was not followed to commit.

#### 11. IMPL — IDENT-14 (2), IDENT-17: a session with a bound on reads can send no application event and query no outcome

`Live::authorize` returns `None` when `peer.verified.bounded()`
(`directory/application/event.rs:213`), and `Request::Outcome` is served
only when the session is not bounded and has no `acts-for` link
(`directory/routing.rs:540`). The specification bounds what such a session
is sent; it does not remove its events. On single-space and multi-space
routes any stated scope and any `acts-for` chain is refused at open
(`session/socket.rs:158-160`), which IDENT-17 permits for a scope the
server cannot apply but which leaves agents with the directory route only.
Read.

#### 12. IMPL — IDENT-15: an agent's application event with evidence is refused with class `policy`

`Live::authorize` returns `None` for
`peer.session.acts_for && m.evidence.is_some()`
(`directory/application/event.rs:223`), and the caller turns `None` into
`rejected(ReasonClass::Policy)` (`event.rs:50-53`). The requirement names
class `evidence`. Space-instance events from such a session do get class
`evidence` (`directory/routing.rs:429-437`). Read.

#### 13. IMPL — IDENT-1: the TypeScript library is not `base/identity`, and the two libraries do not read the hybrid specification's vectors

`base/identity` on the branch is the Ed25519 library of the earlier runtime:
`src/ed25519/*`, no ML-DSA code, no `test/vectors/`. The engine's
TypeScript verifier is `runtime/row-client/src/identity/principal.ts` and
`delegation.ts`. Both libraries read
`runtime/core/identity/tests/vectors/hybrid-identity.json` and
`delegations.json`, which are the engine's own files. The Rust check that
compares them with `base/identity/test/vectors/hybrid-identity.json`
(`runtime/core/identity/tests/vectors.rs:73-81`) runs only if that file
exists, and it does not. What the two libraries do with a signature agrees
with the hybrid specification as far as read: exact length 5,261, key digest
equal to the identifier's digest, context string the UTF-8 identifier of the
principal signed as, payloads beginning `commonfabric/identity/` refused
(`runtime/core/identity/src/lib.rs:234-286`,
`runtime/row-client/src/identity/principal.ts`). Read.

#### 14. IMPL — IDENT-21: which server is an issuer's home is operator configuration

`PeerHome { issuer, peer, generation, journal }`
(`server/src/config.rs:391-396`) decides whether a server is the home
(`journal` present) or mirrors it. The home is not derived from where the
issuer's home space lives, and the mirror carries a list of revoked
identifiers and keys, not a view of a space. Within that arrangement the
lease behaves as IDENT-21 says: `RevocationMirror::revoked` returns `None`
when the lease is not current (`peers/node.rs:647-663`), which refuses the
chain; the home republishes every `LEASE_MS / 3`; a relayed record is
signature-checked on receipt (`peers/node.rs:393-399`) and the peer must be
the configured one (`peers/host.rs:857-872`). The lease is ten seconds with
250 ms of skew. Read.

#### 15. SPEC — IDENT-8, IDENT-11: nothing in a control statement says its issuer is a profile

`Delegation::is_control` is
`kind == Represents && scope == Scope::ALL && expires.is_none()`
(`runtime/core/identity/src/delegation.rs:111-113`). Any principal may sign
that form, so a person can give a device a delegation that never expires
and that the lifetime cap does not touch: `Policy::accepts` passes every
link with no expiry (`session/chain.rs:41-48`). The stock two-server test
does this with an ordinary listed principal
(`runtime/core/server/tests/stock_two_servers.rs:361-369`). The text should
either say how a verifier tells a profile's key from a person's (for
example, a kind `Control` whose issuer must have no other statement, or a
marker in the identifier's use) or say that a control statement is any
principal's permanent full delegation and that IDENT-10's device link must
not use that form. `verify_control` (`delegation.rs:116`) is not called by
the server.

#### 16. SPEC — IDENT-5: "or by a key that represents the issuer" cannot be met with the IDENT-1 signature form

`Delegation::verify` checks the signature against `self.issuer` only
(`delegation.rs:157-167`). A principal signature carries the signer's key
and that key's digest must equal the identifier signed as, so a device
cannot sign a statement whose issuer is the person. The implementation
expresses the case as a further link issued by the device. The text should
say that a representative issues a link of its own under its `represents`
link, and drop the second signer.

#### 17. SPEC — T-IDENT-13: a `create` or `grant` "naming an Ed25519 identifier" is not expressible in the binary messages

Spaces and grant subjects travel as 32-byte digests
(`runtime/core/abi/src`, `directory/create.rs`), and a raw Ed25519 public
key is also 32 bytes. The server cannot tell one from the other. The
textual forms are refused by the parser
(`runtime/core/identity/src/did.rs`; startup refusal tested at
`runtime/core/server/tests/websocket.rs:1279-1420`). The test text should
name the places where an identifier is text (configuration, addresses,
`Open.signing_key`, delegations) and say that a genesis whose signer does
not hash to the space is refused.

#### 18. SPEC — IDENT-18, T-IDENT-12: the race test presumes a revocation is an event of a space

As built (finding 4) a revocation is not an event and is in no batch, so
"admitted to one batch in each order" has no meaning on a deployed server.
If the ruling keeps revocations out of the space plane, T-IDENT-12 needs a
statement of what orders a revocation against an event (for example, the
revocation's acknowledgment against the event's admission).

#### 19. SILENT — IDENT-7, IDENT-11: where a control statement may stand in a chain

`verify_chain` (`delegation.rs:235-290`) accepts a link with no expiry
after any predecessor with no expiry, so two or more control-form links may
follow each other. IDENT-11 says "at the head of the chain". The first
link's scope is unconstrained, and the chain's first issuer is taken as the
access principal whatever its form.

#### 20. SILENT — IDENT-17: a stated role below `reader` is refused at open

`supports_principal_only` requires `scope.role >= Reader`
(`session/chain.rs:142-144`, used at `lifecycle.rs:332`). The specification
does not say whether a scope with no role is a scope the server cannot
apply.

#### 21. SILENT — SERVER-13: the challenge is truncated to 16 bytes for the binary handshake, and two handshakes coexist

`session/socket.rs:112-173` issues a per-connection nonce and uses it once.
The binary `Open` path runs only when a deployment signing key is
configured (`server/src/http.rs:1712-1783`); otherwise the legacy text
proof `cf-auth.<nonce>.<did>.<hex>` is verified (`auth.rs:218-237`), which
carries no chain and no scope. Both verify with `verify_principal_signature`.

#### 22. SILENT — IDENT-16, IDENT-12: no provenance for a represents-only chain, and the profile's person is in no stored record

`Verified::provenance` returns `None` unless the chain has an `acts-for`
link (`session/chain.rs:289-294`), so a profile session writes nothing that
names the person. This agrees with IDENT-12. The specification does not say
whether the side file of finding 2 may sit in a directory other members'
backups include; it holds the issuer and delegation identifiers of an
agent's chain.

#### 23. SILENT — IDENT-3: grant and member subjects are unchecked 32-byte values

Inferred, not followed: kernel label atoms carry a principal as a string
(`Atom::User(String)`), and the server does not check that a granted subject
is the digest of an ML-DSA-65 key. See finding 17.

#### 24. TEST — T-IDENT-2, -3, -4, -5, -7, -8: the unit cases call functions the deployed server does not call

`runtime/core/server/tests/delegations.rs` tests `t_ident_2` to `t_ident_8`
call `chain::verify_open`, `Verified::event`, and `Verified::read` with an
in-memory `Records` and caps of 120,000 and 60,000 ms. `Verified::event`
and `Verified::read` have no caller in `server/src`. The cases show the
library's verdicts, not the server's.

#### 25. TEST — T-IDENT-4: no case for the authorship refusal, the two worlds, or the user-scope rows

No assertion was found that an agent's write to a field requiring the
person's authorship is refused (it would fail, finding 1), that a row above
the read bound is absent in two worlds, or that the agent reads the
person's user-scope rows. Read `delegations.rs`; inferred for other files.

#### 26. TEST — T-IDENT-6: revocation goes through a Rust call, and persistence is the test's own object

`t_ident_6_and_11_four_links_renewal_revocation_and_restore`
(`delegations.rs`, live section) revokes with
`server.sessions.revoke(&owner_token, &record)` and keeps one in-memory
`policy` across the restart and the restore. It does not show that a
deployed server keeps a revocation across a restart, or that a restore of a
backup taken before the revocation leaves it in force. The stock test
`check_home` (`stock_two_servers.rs:351-389`) does drive the binary through
the operator endpoint and sees `closing` with `authority` and a refused
reopen, without a restart or a restore. No case has an event in the queue.
The expiry case uses the wall clock, not the event's time.

#### 27. TEST — T-IDENT-12: the race is simulated in the test body

`t_ident_6_and_12_event_time_and_commit_order` (`delegations.rs:331-405`)
loops over a list in the test and calls `Verified::event`; no batch of a
space is involved and there is no redelivery through a store.

#### 28. TEST — T-IDENT-13: opening is tested on the legacy text handshake only, and several named cases are absent

`t_ident_13_only_principal_proofs_open_a_session`
(`runtime/core/server/tests/websocket.rs:1279`) uses
`cf-auth.<nonce>.<did>.<signature>`. No case sends a binary `Open` with a
64-byte, a 5,325-byte, or an other-principal signature. Genesis has a
flipped-byte and wrong-signer case (`spaces_directory.rs:72-85`) but no
Ed25519 or bound-form case. No case covers the server's description with a
refused form, and no test searches the engine's sources for Ed25519
verification. Delegation and revocation cases exist in the vectors
(`ed25519`, `bound`, `binding`, `replacement`, `otherPrincipal`). My own
search found no Ed25519 verification in `runtime/core` (no Ed25519 crate in
`runtime/core/Cargo.lock`) or in `runtime/row-client/src`; Ed25519 appears
in `runtime/transition/src/{identity,load-probe}.ts` and in the
earlier-runtime parts of `base/identity`, `runtime/fuse`, and
`runtime/state-inspector`.

#### 29. TEST — T-IDENT-11: no case for the root form of the earlier runtime

`delegations.json` has control cases for an expiry, a narrower scope, a
lower role, and a wrong issuer. None is named for or built as the earlier
runtime's root form.

#### 30. TEST — T-IDENT-1: the equality with the specification's vectors is not checked

See finding 13. Both libraries agree with each other on the engine's files
(`runtime/row-client/src/identity/delegation.test.ts:99-113`,
`runtime/core/identity/tests/delegations.rs`). I did not check that every
refused vector differs from an accepted one in one part.

#### 31. TEST — T-IDENT-10: the outage case runs in a helper process, not through a session

`t_ident_10_home_outage_past_expiry_only_stops_delegated_sessions`
(`runtime/core/server/tests/two_servers.rs:1563`) calls
`chain::verify_open` and `Verified::live` in the test's helper with a set
clock. The revocation case has a deployed-binary counterpart
(`check_home`); the outage case does not.

#### 32. TEST — T-IDENT-9: the embedded page's channel is tested apart from the shell, and "no root key in storage" is tested with an injected prompt

`runtime/shell/test/row-shell.test.ts:217` sends each message kind to
`hostChannel` and checks refusals, one confirmed scoped delegation, and
that the statement holds no seed. `guestChannel` is tested in the
`lib-shell` package's test on the branch. Storage is checked in
`row-shell-browser.test.ts:181-203` to hold only `cf.row.device.v1` with
the device seed. The device seed is stored as hex text in `localStorage`,
readable by any script of the shell's origin; the specification does not
forbid that. Since no shipped page calls `bootRowShell` (finding 8), the
test covers the library.

### Conforming, as far as read

- IDENT-23 in the engine: session opening (both handshakes), renewal,
  welcome, the server's description (`session/lifecycle.rs:245-303`; clients
  verify it at `cli/lib/row/client.ts:73-82`,
  `row-client/src/host/transport.ts:44`, `row-client/src/boot/reload.ts:25`),
  genesis (`directory/create.rs:695`), delegations and revocations
  (`identity/src/delegation/wire.rs`), space-review evidence, and peer
  authentication (`peers/wire.rs:261-316`, ML-DSA plus an HMAC over a pair
  secret) all go through `verify_principal_signature`.
- IDENT-7: chain rules in both libraries, including the limit of four and
  narrowing in each part. Field and frame limits admit four links: `Open`
  takes up to four chain entries (`abi/src/session.rs`), and the socket
  limit is at least `MIN_FOUR_DELEGATION_OPEN_BYTES` (65,536;
  `identity/src/lib.rs:48-49`, `server/src/http.rs:1423`). A live four-link
  test exists.
- IDENT-15 for space verbs: an `acts-for` session cannot grant, revoke,
  delete, leave, recover, invite, withdraw, or redeem
  (`directory/routing.rs:90-109`), and cannot obtain a review nonce
  (`space_instance/evidence.rs`).
- IDENT-20 on the directory route, when a policy is configured: liveness is
  rechecked at each request, an expiry timer sends `closing` with
  `authority` (`session/lifecycle.rs:365-381`), and a revocation closes open
  sessions (`refresh_authority`).

### Not gotten to

- IDENT-3 and IDENT-6 beyond the scope encoding: how a `LabelBound` is
  compared with a row's label (`Verified::admits_label` was seen, not
  traced).
- IDENT-9: every owner check for a represents-only session; T-IDENT-3
  (equal bytes, no device key in stored rows) was not looked for.
- IDENT-12 and T-IDENT-7: whether any frame, row, or outcome can reveal a
  profile's person; the two-worlds case.
- IDENT-20: the queue route of a single-space server from admission to
  commit, and whether queued events of an ended session are refused with
  class `policy`.
- IDENT-22: `guestChannel` and the harness's process start were skimmed.
  The harness adapter (`runtime/cf-harness/src/row-adapter/session.ts`,
  `delegation.ts`) was read only for chain verification.
- SERVER-14 beyond the token check at dispatch; SERVER-16 to SERVER-19.
- LIFE-76 and LIFE-77 (the transition tool's handling of profiles and
  Ed25519 statements); `runtime/transition/src/identity.ts` was opened only
  to confirm that Ed25519 is confined there.
- `00-terms.md` and `decisions.md` were not read.
- Nothing was built or run. Line numbers are from the export at
  `8e06454b32`.

## E. Sharing and invitations (23)

Modules: `23-sharing-and-invitations.md` (SHARE-1 to SHARE-19, T-SHARE-1 to
T-SHARE-12), the `sender` role of `21-spaces-and-membership.md`, and the
settings `sender_role` and `invitation_by_secret` of
`08-labels-and-policy.md`.

Paths are relative to the export root
``. `core/`
abbreviates `runtime/core/`. "Traced" means I read the path from the socket
dispatch (`core/server/src/session/socket.rs:622`, directory mode) to the
store. "Inferred" means I read part of it.

### Counts

| Class | Count |
| --- | ---: |
| 1 IMPL | 10 |
| 2 SILENT | 9 |
| 3 SPEC | 7 |
| 4 TEST | 7 |

### What conforms (short, so the findings have context)

The engine side of invitations is on the deployed path and I found no
divergence in it. In directory mode, `invite`, `withdraw`, `redeem` and the
`invitation` preview go from `core/server/src/directory/routing.rs:264-501`
through `receipts.rs:280-303` into
`core/exec/src/space_instance/invitations.rs` and
`core/store/src/invitations/`. Member entry, redemption, use count and
member-change row are written in one SQLite write
(`store/src/invitations/journal.rs:193-237`). Issuer loss of ownership
withdraws in the same write (`journal.rs:87-114`, `records.rs:281-285`). A
principal with a redemption gets the stored result back after withdrawal,
expiry, spending and revocation (`store/src/invitations/mod.rs:323-348`). A
failed redeem or preview and a missing space both end in
`Peer::refuse` (`routing.rs:125-145`, `210-213`, `283-291`, `431-433`,
`468-471`). The secret is not written to the server's write-ahead cursor
(`receipts.rs:284-303`). Open issuance is refused unless
`invitation_by_secret` is set, and both settings default to off
(`core/server/src/directory/create.rs:36-46`).

The divergences are in what surrounds the engine: the product protocols, the
sender's reads and queue share, and the tests.

### Findings, ordered by consequence

#### 1. IMPL. SHARE-18, T-SHARE-11: no shipped client runs the join, leave, or offer protocol

- `runJoinProtocol`, `runLeaveProtocol`, `runOfferProtocol`
  (`base/pattern-language/fidelity/home-protocols/protocols.ts:54-168`) are
  called only from `protocols.test.ts`. A search of the whole branch finds no
  other caller.
- The shell's join page (`runtime/shell/src/row/join-link.ts:72-88`,
  `172-181`) sends `redeem` and nothing else. `InvitationClient.redeem` returns
  `Promise<void>` (line 36-38), so the role and root address are discarded.
  The page then shows "Joined". It writes no row in the home space and opens
  no subscription to the root.
- `bootRowShell` (`runtime/shell/src/row/update-controller.ts:57-61`) is the
  only caller of `mountJoinPage`, and `bootRowShell` is called only from
  `runtime/shell/test/`. The only implementations of `InvitationClient` are in
  `runtime/shell/test/row-shell-wire.ts:112` and test mocks.
- The CLI has no `invite`, `redeem`, or protocol command. Its generic `call`
  uses a random event identifier kept in a local journal
  (`runtime/cli/lib/row/operations.ts:246`), so a `leave` sent from it depends
  on the client that began it.

Consequence: the failure SHARE-18 exists to prevent ("a member with no entry
in their list of spaces") is the only behavior the shipped join page has.
Certainty: traced (branch-wide search plus the files read).

#### 2. IMPL. SHARE-18, SHARE-19, product table: the protocol verbs are in a plan that is not the product Home

`patterns-row/system/home-protocols/main.tsx` exports a pattern named `Home`
with `recordSpace`, `removeSpace`, `deliverOffer`, `acceptOffer`,
`dismissOffer` and the `verbRoles` declaration (lines 105-122).
`patterns-row/system/home/main.tsx` and `model.ts` export a different `Home`,
the one with the owner's directory UI. It has no `deliverOffer`, no
`verbRoles`, and its lists of spaces (`spaces`, `shared`) are written by
`addSpace`, `adoptSpace`, `registerSharedSpace` (`model.ts:117-296`).
`patterns-row/README.md:33-37` says the protocols plan is "a separate locked
plan". A row written by `recordSpace` therefore does not appear in the list
the product Home shows, and the product Home has no verb that admits senders.
Certainty: read both sources and the lock; did not run either.

#### 3. IMPL. SHARE-18 (wave 50 finding H, state at this head): a second leave is not always distinct from the first

The head no longer uses a retained membership position. `runLeaveProtocol`
(`protocols.ts:96-115`) reads the home `spaces` view, takes the row
identifier of the row for the space, and derives both steps from
`space || rowId`. That closes the case the wave 50 audit named: a second
device reads the same row and sends the same two events, and a join after a
complete leave makes a new row, so its leave is distinct
(`protocols.test.ts:359-372`).

It leaves this case open. `recordSpace` is an upsert by `spaceId`
(`patterns-row/system/home-protocols/main.tsx:44-57`), so the row survives
when a person rejoins before the home step of the first leave has committed:

1. Device A: `leave` commits in the target; A stops before `removeSpace`.
2. Device B: joins again by a new invitation. `recordSpace` finds the old row
   and updates it. Same row identifier.
3. Any device runs leave. The derived `leave` identifier equals the first
   leave's. The target's space instance finds the first receipt and returns
   it without removing the entry
   (`core/exec/src/space_instance/verbs.rs:137-139`). The protocol then
   removes the home row. The person is still a member and has no entry.

The same result follows if device A resumes its first leave after step 2:
its `removeSpace` removes by `spaceId` (`main.tsx:59-68`) and deletes the row
of the second membership. The README states the precondition ("Finish cleanup
before rejoining the space", `README.md:57-61`) but `runJoinProtocol` does not
check it and no test covers a join between the two leave steps.
Certainty: read end to end; not run.

#### 4. SPEC. SHARE-18: what the requirement has to state for finding H to be satisfiable

SHARE-18 says each step's identifier derives "from the invitation's or the
space's identifier and the step", and the leave row of the table says
"`leave`, then the removal of the row in the home space". A person can be a
member of one space more than once over time, and neither identifier
distinguishes the first membership from the second. The implementers had to
invent a third input (first a position, now a home row identifier). The text
should state:

1. **What identifies one membership.** For a join by redemption the
   invitation's identifier is sufficient, because SHARE-10 says an invitation
   never adds a principal twice. For a membership made by `grant` or `create`
   there is no invitation; the only identifier is the position at which the
   principal's own entry was added.
2. **Where a client of the principal reads it.** State that the home row for
   a space records that identifier, written by the step that records the
   space, and that every later step reads it from the home row.
3. **The derivation of each step.** Record: space, membership identifier,
   step. Leave: the same. Home removal: the same.
4. **That the home removal names the membership** and removes only a row that
   records it, so a removal that arrives after a later join changes nothing.
   And that recording a new membership never keeps the old one's identifier.
5. **What a repeated `leave` returns** (finding 5).
6. **What a second device is given** (finding 6).

Is the data in rows a client can read today?

- Home row identifier: yes, and it is what the head uses. It is not
  sufficient, because the row is reused (finding 3).
- Invitation identifier: the joining client has it from the link, and an
  offer row in the home holds it (`Offer.invitationId`). The `spaces` row does
  not (`Space` has `spaceId`, `rootAddress`, `title`, `role`, `joinedAt`).
- Position of the redemption: the committed `redeem` outcome carries it as
  `positions.space`, and a repeat returns the original position
  (`core/exec/src/space_instance/invitations.rs:527-547`). So a client that
  redeems can store it. `runJoinProtocol` drops it.
- Position of an entry made by `grant`: not readable by the grantee. `members`
  and `changes` are for owners (SPACE-16); `me` returns the role and
  `fromOwnEntry` only (`core/server/src/directory/views.rs:50`, `615-621`).
  `redemptions` is also for owners, so a redeemer cannot read its own
  redemption.

So for joins by redemption the data exists and a pattern change suffices
(store the invitation identifier or the outcome's position in the home row,
and pass it to the removal). For memberships by `grant`, SPACE-16 would have
to add the position of the caller's own entry to `me`, or SHARE-18 would have
to say the home row's own identifier is the membership identifier and forbid
reusing a row across memberships.

#### 5. SPEC. SPACE-11 against CALL-8 and SHARE-18: a repeated `leave` cannot return its recorded outcome

SHARE-18 says "each step is redelivered or run once". SPACE-11 says every
message from a principal with no role gets the refusal a missing space gets,
with two exceptions that do not include `leave`. After `leave` commits the
principal usually has no role. The implementation follows SPACE-11: the
redelivery is refused at `core/server/src/directory/routing.rs:280-291`
before any receipt lookup, and the `outcome` query takes the same gate.
`verbs.rs:122-124` does the same below it. The fixture accepts either answer
(`protocols.test.ts:843-845`).

So neither the sender nor a second device can read that the leave took
effect. They infer it from a refusal that also means "space deleted",
"revoked", and "never a member". Where `everyone` has a role the principal
keeps a role, the redelivery does return the receipt, and `me` returns
`fromOwnEntry: false`, which is also what it returns when the principal has an
own entry lower than `everyone`'s (`core/exec/src/space_instance/views.rs:97-104`).
The home-protocols README requires more than the wire gives: "A refusal alone
is insufficient" (`README.md:57-59`).

The text should say that for `leave` the missing-space refusal is the
confirmation, or except a redelivered `leave` and its `outcome` query in
SPACE-11, and should make `me` say whether the caller has an entry of its own.

#### 6. SPEC. SHARE-18 and T-SHARE-11 against SHARE-6: a second device cannot repeat a join by link

T-SHARE-11 has "a second client of the same principal, with no state from the
first" run the protocol. For an open invitation the first step needs the
secret, and SHARE-6 keeps the secret out of every store. A repeated `redeem`
must present it again (`core/store/src/invitations/mod.rs:327-332`; SHARE-10
does not say). No message lists the spaces a principal has a role in
(SPACE-24) and the redeemer cannot read `redemptions`. So after a cut between
the target's commit and the home's commit, a second device has nothing to
read that says a join is incomplete. The shipped protocol records nothing in
the home before redeeming.

The text should say which of these holds: the second client is given the
link; or the protocol first writes an intent row in the home (space and
invitation identifier, no secret), and a client that finds one completes it
by reading `me` and resolving the root, without `redeem`.

The offer has the same gap on the sender's side. If the offering client stops
after `invite` commits and before the event to the receiver's home, a second
device of the offerer can read the invitation in `invitations` but nothing
marks it as an offer awaiting delivery.

#### 7. IMPL. SHARE-17, T-SHARE-10: the sender's queue share and rate are not on the deployed path

`SenderQueueQuota` (`core/exec/src/space_instance/sender.rs:150-196`) is
constructed only in `core/exec/tests/invitations_senders.rs:996`. The
directory dispatch has no `busy` response and no rate for any role: a search
of `core/server/src/directory/` for busy, rate, limit and quota finds only
the creation limit. `Limits.events_per_principal_instance_per_second`
(`core/server/src/queue.rs:60`) belongs to the configured-space queue, which
directory spaces do not use. Certainty: traced.

#### 8. IMPL. SHARE-11: preview reads are not counted against a rate limit

Same search. `routing.rs:330-379` serves the `invitation` view with no
counter per principal, per server or per space. A principal with no role can
probe invitation identifiers and secrets at the socket's rate.
Certainty: traced.

#### 9. IMPL. SHARE-15, SPACE-10, SPACE-16: a sender reads no row, including rows whose label names it, and cannot read `me`

- Application reads require `reader`:
  `core/server/src/directory/views.rs:494-497` and
  `application/read.rs:49-52`. `check_row_read` and `sender_may_read_row`
  (`sender.rs:35-43`, `77-89`), which implement "rows whose label names it",
  are called only from tests.
- The space instance's views require `reader` too
  (`views.rs:153`, `556-561`), so a sender is refused `me`, which SPACE-16
  gives to "any principal with a role". `describe` lists a sender only the
  verb `leave` (`views.rs:171-173`), though `redeem` is callable.

The implementation is stricter than the text. The offer protocol does not
need the missing reads, but T-SHARE-9's "rows whose label names it" case
passes only against the unused functions. Certainty: traced.

#### 10. IMPL. SHARE-4 and "Settings for proposed relaxations": redemption by secret is not behind the setting

`Settings.invitation_by_secret` is read in one place, at issuance
(`core/store/src/invitations/mod.rs:222`). `preview_invitation`,
`redeem_invitation` and `Invitation::admits`
(`mod.rs:280-350`, `records.rs:141-150`) admit by digest whatever the setting
is. A deployment that issued open invitations and then turned the setting off
still admits principals by secret until those invitations expire. The table
says that with the setting off "every invitation names its addressee".
Off by default holds. Certainty: traced.

#### 11. IMPL. SHARE-19, wave 50 finding B: the shipped home plan gets its owner only from a fixture

At this head the directory server does bind inputs: `bind_inputs`
(`core/server/src/directory/application/mod.rs:287-382`) maps an instance
binding made at `instantiate` to the plan's input slot, and
`core/server/tests/space_admin_wire.rs:980-1044` drives it over a socket,
with the owner disconnected while a sender delivers, then reconnected, and
across a restart. That test uses a synthetic `Inbox` source (lines 861-874)
in an ordinary space with `sender` granted to one named principal.

The shipped `home-protocols` plan is exercised only by the fixture in
`protocols.test.ts`, which inserts the owner row and the input mapping into
an in-memory `World` (`482-512`), labels everything public (`486-498`), keeps
home rows in memory, and uses no server. Nothing in the branch creates a home
space, installs this plan in it, binds `owner`, or grants `everyone` the
`sender` role. The fidelity README says so (`README.md:77-81`). Event and read
evaluators still receive empty `query_bindings` and `authority`
(`application/event.rs:306-307`, `read.rs:77-78`); I did not determine
whether the home plan needs either. Certainty: traced for the synthetic
path, read for the fixture.

#### 12. IMPL. SHARE-16: the commit check reads the operation label, not the label of what is stored

`check_sender_commit` receives `run.changes[*].label`
(`application/event.rs:368-386`). That field is the run's operation label
joined with the admission label (`core/exec/src/runtime/machine/state.rs:651`,
`731-732`). For a created row the admission label includes each field's
label (`state.rs:702-708`). For `Change::Set` it does not: the value's label
is checked against the destination's ceiling (`state.rs:734-738`) and is what
gets stored as the field's label (`event.rs:533-534`), and the sender check
never sees it. A sender's handler that sets an existing field to a value
labeled for a principal that is not an owner would pass. The home plan only
creates rows, so it is unaffected. Certainty: inferred from the three sites;
not run, and I did not construct a plan that does it.

#### 13. IMPL. SHARE-4, SHARE-5, SHARE-6: no shipped surface redeems an addressed invitation or issues any invitation

`consumeRowJoin` requires a fragment of at least 16 bytes
(`join-link.ts:109-125`) and always sends a secret. An addressed invitation
has none, and with `invitation_by_secret` off, which is the default, addressed
invitations are the only kind. No shipped client produces the review evidence
for `invite`: `spaceVerbs.invite` is used only in
`runtime/row-client/conformance/matrix.ts:744` and tests. Certainty: branch
search.

#### 14. SPEC. SHARE-18 against the retry window

SHARE-18 relies on redelivery. After the retry window a redelivery is
rejected as `expired` (T-CALL-7), and
`application/event.rs:98` returns that for a home event. A protocol resumed
later than the window cannot learn from a redelivery whether its home step
ran. The text should require each step to be safe to run again by its effect
and to have a read that shows the effect. `redeem` already is (SHARE-10);
`recordSpace` and `removeSpace` as built are.

#### 15. SPEC. SHARE-14 to SHARE-19 with `sender_role` off

The offer row of the product table and SHARE-19's example need a home verb
that admits senders. With `sender_role` off, the default, no subject holds
`sender` and the verb is unreachable to a stranger. The module does not say
what a product does for an offer then. The shipped `runOfferProtocol` has no
other path.

#### 16. SPEC. SHARE-10 against the join protocol and the "joined" row of the table

After a revocation, `redeem` still commits and returns the original role
(SHARE-10, T-SHARE-3). The table says a committed `redeem` tells "joined".
`runJoinProtocol` records the home row from that result before it opens the
root (`protocols.ts:60-76`), so a join cut before the home step and repeated
after a revocation writes a row for a space the person has no role in. The
table should say that "joined" is a committed `redeem` and a role in `me`, or
the protocol should record after the root opens.

#### 17. SPEC. T-SHARE-5 against the preview

T-SHARE-5 says "no request is sent before the person asks to join". The
product table has the page preview first. The shipped page sends the preview,
with the secret, when the person presses "Preview invitation"
(`join-link.ts:153-171`). SHARE-6 restricts only `redeem`. The test text
should say: no request before the fragment is removed and the person acts,
and no `redeem` before the person asks to join.

#### 18. SILENT. SHARE-14, PLAN-51: how a verb declares its role

The specification does not say how a pattern declares a verb's role. The
implementation reads an exported output named `verbRoles`: a constant record
whose fields, in lexical order of the verb names, hold `"sender"`,
`"reader"`, `"writer"` or `"owner"`
(`core/server/src/describe/roles.rs:15-94`). The server evaluates it at each
event and each describe. A declaration that is incomplete or depends on input
makes `verb_roles` return `None`, and then every verb of the instance is
refused (`application/event.rs:209-212`). The name is reserved by the server
and not by the compiler or the plan's interface.

#### 19. SILENT. Settings scope

The table says each setting is "read per space from the deployment's
configuration". The implementation has one value per deployment, in
`creation.json` (`core/server/src/http.rs:830-835`,
`directory/create.rs:36-46`), with `invitation_lifetime_ms` beside them.
Single-space and configured multi-space modes have no space instance, so
neither feature exists there.

#### 20. SILENT. Limits on issuance

Lifetime defaults to 0, which refuses every `invite` until configured
(`store/src/invitations/mod.rs:214-215`). Uses have no configured bound
(any value to 2^32-1). The note limit counts Unicode scalar values. An open
invitation whose note contains its secret is refused (`mod.rs:223-231`).

#### 21. SILENT. `withdraw` from a session that acts for an owner

SHARE-7 says `withdraw` needs no evidence and does not mention delegation.
The implementation refuses it to a session with an `acts-for` link
(`routing.rs:97-108`, `invitations.rs:356-358`).

#### 22. SILENT. A repeated `redeem` and a preview after spending

A repeat must present the secret again. A redeemer whose invitation is now
spent, withdrawn or expired gets no preview, though its `redeem` commits
(`mod.rs:293-298` against `330-332`). SHARE-11 says "that the caller could
redeem".

#### 23. SILENT. SHARE-11, SHARE-12: positions

A successful preview is a `first` message that carries the space's position
and generation to a principal with no role (`routing.rs:349-359`). `invite`
and `withdraw` advance the same position that every member's frames carry
(`invitations.rs:500-505`, `receipts.rs:298`), and publication is limited to
owners (`routing.rs:491-492`, `664-670`). A member who is not an owner
therefore sees the position advance without a visible change. SHARE-12 says
such a member learns nothing "including whether either changed". The member
cannot tell an invitation from a grant by this.

#### 24. SILENT. Home spaces

`invite` in a home space is refused with `guard`, and `redeem` and the
preview there get the uniform refusal (`invitations.rs:223`, `278-280`,
`437`). This follows SPACE-13; SHARE does not state it. A home is recognized
by the space identifier equaling the first owner's principal
(`space_instance/mod.rs:141`).

#### 25. SILENT. The owner of a home pattern

The pattern's `owner` is an input bound by whoever sends `instantiate`, and a
writer can rebind it with `bind` (`views.rs:242`,
`space_admin_wire.rs:1021-1039`). Nothing ties it to the owner of SPACE-13.

#### 26. SILENT. Result and evidence encodings

`redeem` returns the root as a reference to the instance identifier captured
at the first redemption, not an address
(`invitations.rs:164-169`, `records.rs:53-65`). The evidence for `invite`
signs a digest over a purpose-built byte layout with the secret replaced by
its hash (`invitations.rs:43-63`), where SPACE-25 says the `abi` encoding of
the arguments.

#### 27. TEST. T-SHARE-9

`t_share_9_...` (`core/exec/tests/invitations_senders.rs:879-957`) calls
predicates (`admits_verb`, `may_read_outcome`, `sender_may_read_row`,
`check_row_read`). It sends no offer, receives no outcome, opens no
subscription, and compares no bytes between two worlds. The server test
`installed_verbs_use_their_declared_roles`
(`space_admin_wire.rs:629-748`) does send a sender's event and a refused
read over a socket, in an ordinary space with one named sender. No test has a
home space with `everyone` as `sender` on a server, and none has two
strangers.

#### 28. TEST. T-SHARE-10

`t_share_10_every_write_...` calls `check_sender_commit` with hand-built
labels. `t_share_10_saturated_...` exercises the unused `SenderQueueQuota`.
No event gets `busy`, and no member's event is timed.

#### 29. TEST. T-SHARE-11

The test (`protocols.test.ts:312-375`) cuts by throwing in the client after
the writer commits and keeps the writers alive; the README says it "does not
simulate server recovery". Home rows are an in-memory `World`. It runs the
helper functions, which no shipped client calls. "Listed when a client first
connects" is an evaluation of the view in the fixture.

#### 30. TEST. T-SHARE-12

Absent. No test compares the names of the space instance's views and verbs,
the routes, or the configuration keys with the specification's lists
(`spaces_directory.rs:520` checks a count). No test lists the data directory.
The directory holds, per space, a `cursor`, one `receipt-<hash>` file per
settled event with an optional `.provenance`, and `deferred-receipt-*` files
(`core/server/src/directory/receipts.rs:44-88`, `129-136`), which are not in
the list T-SHARE-12 gives. The space instance also has views `history` and
`branches` and verbs beyond those of modules 21 and 23; other modules may add
them and I did not check.

#### 31. TEST. Settings off and on

"A test that depends on a setting runs with it off and with it on." Every
server test runs with both on (`core/server/tests/support/directory.rs:31-39`).
The off cases of T-SHARE-1 and T-SHARE-9 are asserted at the store and exec
layers only (`invitations_senders.rs:227-231`, `881-884`).

#### 32. TEST. T-SHARE-4 and T-SHARE-5 on a server

On a socket, `space_admin_wire.rs:284-347` compares the `redeem` response for
a missing space with those for a wrong identifier, a missing secret and a
wrong secret, from byte 18 on. Withdrawn, expired, spent and
addressed-to-another are compared at the exec layer against `not_found`, and
the preview's refusals are not compared as bytes anywhere. The search for the
secret covers the space's files and encoded receipts
(`invitations_senders.rs:700-757`); the server's log, its routes and the
frames sent to sessions are not searched. The shell part runs against a
substitute page object and a mock client (`row-shell.test.ts:411-461`).

#### 33. TEST. T-SHARE-2 and T-SHARE-3

T-SHARE-2 restores file prefixes under a `SpaceInstance`
(`invitations_senders.rs:413-465`); no server is stopped, and the server's
own cursor and receipt index are not part of it. T-SHARE-3's "every order of
three events in one batch" is tested as serial orders; space-instance events
are not batched.

### Not reached

- SHARE-5: `evidence.rs` and `directory/review.rs` (nonce issue, signature
  verification, what the surface kind records) not read.
- SHARE-13 against LIFE-24: I read the restore path of the sidecar journals
  but not the recovery code that rewinds a space, so "a recovery leaves the
  redemption" rests on the exec test.
- SHARE-15, CALL-15: `check_delivery` (`core/server/src/exec_core.rs:2680`)
  for a sender's own outcome, and whether the outcome's positions differ
  between T-SHARE-9's two worlds, not traced.
- The labels a real installation gives the home plan's offer rows
  (`MaxConfidentiality<…, []>`), and whether a sender's event to a private
  home instance passes the instance-label and binding-label checks in
  `directory/views.rs:294-313` and `application/mod.rs:228-235`.
- The peer path: `core/server/src/peers/wire.rs:402` carries `sender`; not
  read.
- `Live.position` after a stop between the space instance's commit and the
  cursor save (`receipts.rs:95-144`, `295-301`).
- `core/exec/src/space_instance/journal.rs` (record encoding) and every
  `RULING-PENDING` marker's placement.
- SHARE-1 and SHARE-2 beyond a word search of the server and exec sources for
  product names, which found none.

## F. The transition (13) and surfaces (24)

Implementation: export of `compiled-row/v2` at `8e06454b32`. Paths below are
relative to the export root unless they start with `git:` (read from
`origin/compiled-row/v2` because the file is not in the export).

| Class | Count |
| --- | ---: |
| 1 IMPL | 12 |
| 2 SILENT | 10 |
| 3 SPEC | 5 |
| 4 TEST | 5 |

### The question about the rehearsal report

`runtime/transition/REHEARSAL-REPORT.md` says the September 9 copy carried
zero entities because 220 Topic arguments and 289 comments have no label and
the space's access-control document is absent.

- **Which requirement.** The last sentence of LIFE-34: "A source document
  with no label, or with a label class the carry map does not name, is not
  carried." The tool implements it at `runtime/transition/src/source.ts:177-203`
  (`labelReason` returns `missing-label` when `doc.cfc` is undefined or has no
  root entry). T-LIFE-6 requires exactly this outcome. The absent
  access-control document is a separate cause: under LIFE-77 a space "whose
  carried members hold no owner is not carried", and under LIFE-35 the check
  needs each viewer's access in the source. In the code the absent document
  does not block a write; it makes every carried item a difference in the
  check (`src/verify.ts:125-135`, `!copy.acl`).
- **Does the specification give the tool a way to carry it?** No. LIFE-34 is
  categorical, a carry map can only name label classes of labeled documents,
  LIFE-27 rules out an accommodation in the engine, and LIFE-38 has the tool
  read copies as they are. The only route the text leaves is outside the
  tool: label the data and write the access-control document in today's
  runtime before the stop of LIFE-36, or have each person issue the data again
  after the engine opens (the open question "Authorship of carried data").
  See SPEC-1 and SPEC-2.
- **The report's attribution is incomplete.** The same run would have carried
  zero if every document had a label, because no carry map matches the real
  layout. See IMPL-2.

### Findings, ordered by consequence

#### IMPL-1. LIFE-77, LIFE-28, decision D31: the tool makes no space, saves no pattern, grants nothing, and never leaves

- `runtime/transition/README.md:5-7`: "The operator provisions the target
  spaces, memberships, installations and transition principal before running
  it. The client does not create spaces or issue grants."
- `runtime/transition/src/transition.ts:278-329` and `src/target.ts:67-100`:
  the run opens one session, subscribes with an empty window, calls
  `describe`, and sends `event` messages. A search of `runtime/transition/`
  (tests excluded) for `create`, genesis, `grant`, `leave`, `save`,
  `review`, and a terminal prompt finds none.
- The target space, its members, its pattern owner, and its installed plan
  come from the server's configuration file: `principals`, `pattern_owners`,
  `space`, `plans`, `bootstrap` (`runtime/transition/test/transition.test.ts:200-214`,
  `runtime/transition/rehearsal.ts:116-129`, parsed at
  `runtime/core/server/src/main.rs:32-73`). The inventory then names the
  target space and instance by hex identifier (`README.md:93-128`).
- Consequences against the text: no signed genesis naming the transition
  principal, no `grant` with `terminal` evidence, no operator confirmation of
  member lists, no rule that a space with no carried owner is skipped, no
  `leave`. The transition principal is the configured pattern owner of every
  target space when the run ends, where LIFE-77 allows it a role in one
  space only. D31 rejects "a host operation writes carried spaces and their
  members"; provisioning by the server's configuration file is that
  alternative. The plan's M11.4 and M11.5 both state the rule the code does
  not follow.
- The protocol the tool would need exists (`runtime/row-client/src/protocol/space.ts:26-38`,
  `runtime/core/exec/src/space_instance/mod.rs:53-55`), so this is missing
  work in the tool, not a missing contract.
- Certainty: read the write path end to end.

#### IMPL-2. LIFE-29, LIFE-38, T-LIFE-5: no carry map matches the real Topics layout, and the rehearsal attributes the empty result to LIFE-34 alone

- The built-in catalog for a real snapshot is four (pattern, schema) pairs,
  all declared `state: "view"` and kind `topic-view`
  (`runtime/transition/src/topic-inventory.ts:16-38`). The run carries
  `["topics", "comments"]` (`rehearsal.ts:152`). No document can classify as
  either kind, so `write` never reaches a verb for real data, labeled or not.
- The durable data is the argument document behind each Topic result, with
  comments in a list as 288 whole-document links and one inline value, and
  author names under `createdBy.name` or `createdByName`
  (`topic-inventory.ts:64-72, 142-165`). The carry maps expect one document
  per topic that carries its own pattern identity, a `topic` back-reference
  on each comment document, and `createdBy.name` only
  (`src/maps.ts:68-101`).
- `excluded()` adds one to `unmappedLabels` for every such document
  whatever its label is (`topic-inventory.ts:87-100`), and `disposition()`
  prints `empty-unlabeled-held-for-LIFE-34` (`rehearsal.ts:240-252`). The
  report's "Unmapped labels 220 / 289" column is therefore unconditional.
  The count of documents with `cfc` undefined is measured, so the LIFE-34
  statement is true, but it is not the only cause.
- The report's closing paragraph does ask for "a carry map for durable
  arguments and linked and inline comments". The headline does not say that
  the map is missing.
- Certainty: read the code path; did not run it.

#### IMPL-3. LIFE-76: the bound ML-DSA-65 identifier is written to nothing in the target

- LIFE-76 has the tool write the bound key's identifier "wherever a carried
  member entry, label, or user-scope value named that principal". The tool
  writes no member entry (IMPL-1), accepts only the label class `public`
  (`src/maps.ts:35`, `src/source.ts:199-201`), and leaves every user-scope
  document behind as `unsupported-scope` (`src/source.ts:230-233`). No
  built-in carry map has a field of type `principal` (`src/maps.ts:67-136`).
- The verified map from earlier to new identifiers reaches two places: the
  report (`src/transition.ts:322`) and the check's test of whether a viewer
  was in the source's access-control document (`src/verify.ts:99-103`).
- "The tool reads, from the record that decides it in the runtime this
  engine replaces, the binding": the tool reads bindings from the operator's
  inventory file (`cli.ts:35-42`, `src/identity.ts:116-143`) and verifies
  each signature. It reads no record of today's runtime. `README.md:136-139`
  says the signature "cannot establish when the service accepted the
  binding", so a superseded binding verifies.
- A profile gets a new key and control statement
  (`src/identity.ts:83-113`, `runtime/row-client/src/identity/delegation.ts:334-345`),
  the earlier root statement is verified (`src/identity.ts:148-155`), and the
  key is not kept. The profile is then a member of nothing, because nothing
  is granted.
- Certainty: read end to end.

#### IMPL-4. LIFE-77: the `home` carry map carries home-space documents into rows only the transition principal can read

- `src/maps.ts:121-135` maps a home document's `role`, `spaceId`, and `title`
  to the verb `recordSpace`. The handler refuses any issuer but the Home's
  owner, and the `spaces` view returns rows only when the viewer is that
  owner (`patterns-row/system/home-protocols/main.tsx:40-57, 105`). The
  issuer is the transition principal, so the rows are in a Home it owns and
  no person can read them.
- LIFE-77 says a home space is not carried, and that the tool writes each
  person's carried-space addresses as rows "each row readable by its
  person" in a space it makes for that purpose. Neither is built. The map is
  labeled `public`, has no column for the person, and no test exercises it
  (`runtime/transition/test/` has no `home`, `lunch-poll`, or `fabrichat`
  case).
- Certainty: read the map and the pattern; the path is untested.

#### IMPL-5. LIFE-75 and module 24, the command line: seven commands exist, and no command produces evidence

- `git:runtime/cli/commands/row.ts:120-232` defines `resolve`, `describe`,
  `read`, `call` (with `--retry`), `save` (with `--check`), `source`, and
  `journal`.
- Absent as commands: follow a view, find an outcome (`outcome` message),
  create a space, change members, issue, withdraw, and redeem an invitation,
  issue, list, and revoke a delegation, bind and release a name,
  instantiate, bind, remove, forget, branch, merge, discard, undo, recover.
  The verbs of the space instance that need no evidence can be reached
  through the generic `call` on `~space`, and its views through `read`, which
  is not "one command for each".
- No code in `runtime/cli/lib/row/` sends `review` or signs evidence of kind
  `terminal`. `live-admin.test.ts:354-359` asserts that `revoke` from the
  command line is refused with class `evidence`. The test creates its space
  with a protocol helper, not the command line (`live-admin.test.ts:33-60`).
- Module 24 rows marked served that the command line does not do: "Create a
  space", "Follow a view until stopped", "Rehearse a change and read an
  earlier state", "Issue, list, and revoke a delegation", "Change members,
  issue an invitation, delete a space, or recover, from a terminal".
- No client in the export sends `outcome`, `create`, or `review` outside
  tests and the conformance kit (search for `kind: "outcome" | "create" |
  "review"` in non-test TypeScript).
- Exit statuses do tell the classes apart (`exit-codes.ts:12-47`), and every
  address goes through `parseAddressLenient` and `formatAddress`
  (`address.ts:12-47`).
- Certainty: read the command file and the library.

#### IMPL-6. LIFE-64, LIFE-66, LIFE-67, LIFE-53: the command line's `save` carries no condition and no event identifier, and `--check` is a deliberately wrong claim

- `runtime/cli/lib/row/operations.ts:336-375`: `save` sends `space`,
  `bundle`, `lockMode`, and for `--check` an `expectedPlanHash` of 32 random
  bytes, then reports the server's `mismatch` as `checked` with the plan
  hash and compiler version.
- The protocol has `condition`, `check`, `branch`, and `clientEventId` on
  `save` (`runtime/row-client/src/protocol/messages.ts:171-182`). The
  command line sets none of them.
- Effects: a save sent again after a lost response is a new save (LIFE-66);
  two editors overwrite each other (LIFE-64); `--check` returns no list of
  changes, tests no condition, and does not say whether an install would be
  refused (LIFE-67); a claim is compared before any event (LIFE-65), so a
  principal who may not save probably gets exit 0 from `--check` where
  T-LIFE-18 expects the refusal of a save (inferred from LIFE-65's order,
  not traced in the server); there is no command to rehearse a plan upgrade
  and report its changes (LIFE-53), because `save` cannot name a branch.
- Certainty: read the client; server ordering inferred.

#### IMPL-7. Module 24, the shell: the row shell has no production entry

- `bootRowShell`, `mountJoinPage`, `mountRowGuest`, and `embeddingBuild`
  (`runtime/shell/src/row/`) are called only from tests and from the test
  page `git:runtime/shell/test/row-shell-page.ts:144`. A search of the branch
  for importers of `@commonfabric/shell/row` or `@commonfabric/lib-shell/row`
  outside tests finds only `src/row/` itself.
- `update-controller.ts:45-54` takes a `Runtime` whose `display`, `listen`,
  `peer`, and `host` the caller supplies. The panels `members`, `history`,
  and `inspector` are names in the location and nothing draws them
  (`location.ts:14, 24-29`).
- Rows marked served with nothing in the shell package behind them: sign in,
  the home space's list, show an empty space, manage members and
  invitations, browse history and go back, return a pattern to an earlier
  version. What is built in `src/row/`: the location with one address
  component, the join link with the secret removed before any request
  (`join-link.ts:97-127`), the notice for unsettled events before a new
  build, the host bridge, and the guest frame with no network access.
- Certainty: searched callers on the branch; did not read
  `git:runtime/lib-shell/src/row/` beyond its exports.

#### IMPL-8. Module 24, the agent harness: the adapter has no production caller and lacks four served rows

- `connectRowAdapter` is imported only by tests (branch search for
  `connectRowAdapter` and `row-adapter` outside the directory and outside
  `*.test.ts` finds only the command line's use of `handles.ts`).
- "Stop waiting and find the outcome later": no `outcome` message and no
  timeout. `session.ts:376-384` waits for a frame without limit.
- "Learn of new requests without polling": every read is `once: true`
  (`mod.ts:199-203`). The adapter holds no following subscription.
- "Find an instance by name": a session targets `~root`, `~space`, or the
  first root of `/api/bootstrap`, and resolves no bound name
  (`session.ts:221-288`).
- "Make, name, and revise an instance": the adapter sends no `save`.
- "Hold an action for a person's review": a call to a reviewed verb is kept
  in a map in the adapter's process and returned by `proposals()`
  (`mod.ts:338-352, 368-373`). Nothing stores it where a person's shell
  could commit it.
- Built as the rows say: the `acts-for` chain and a stated read bound at
  `open` (`session.ts:136-147`, `delegation.ts:46-117`), tools from
  `described` with a class from declared effects (`tools.ts:34-84`), handles
  per turn (`handles.ts:13-60`), the event identifier from the response and
  the ordinal (`outcomes.ts:13-25`), and no second sending after a withheld
  or undisclosed result (`mod.ts:353-360`).
- Certainty: read the adapter end to end.

#### IMPL-9. LIFE-50: the inspector has two decoders, and one path uses no core

- `runtime/state-inspector/row/reader.ts:103-123` reads any table by
  column in TypeScript. Members, member changes, invitations, redemptions,
  delegations, revocations, names, instances, sources, modules, the plan
  history, the outbox, and events come from it (`reader.ts:192-198,
  253-313`); the native decoder fills in selected payload columns only.
- When `meta` has no `store_instance_id`, the whole report is built in
  TypeScript: relation tables matched by name, the label dictionary from
  `label_dict`, and `batch_log` raw (`reader.ts:233-252, 308, 383-386`).
- With the native path, the decoder is `decode.rs` compiled against the
  core's crates by `cargo` and `rustc` at inspection time
  (`row/native.ts:20-77`), on a private copy that the store may recover
  (`decode.rs:1-2, 73-75`). The original's bytes are hashed before and after
  (`reader.ts:370-378`), so read-only holds.
- LIFE-51 and LIFE-74 are covered by section name (`reader.ts:275-319`). I
  did not read the test's assertions.
- Certainty: read the reader; the fallback's reachability on a store this
  server writes is inferred from the `meta` key.

#### IMPL-10. Module 24, the mount: four served rows are not built

- "Read and replace a pattern's source as files": `runtime/fuse/row-mount/vfs.ts`
  sends no `source` and no `save`.
- "Give an agent's sandbox a view of a space": `connection.ts:77-95` opens
  with a key and a read bound over `fullScope`. It cannot present a
  delegation.
- "Find the outcome of an interrupted write": unsettled events are a map in
  memory (`vfs.ts:137`), one reconnect is tried inside the write
  (`vfs.ts:262-271`), `retry()` is reachable from no file operation
  (`fuse.ts:109-244`), and no `outcome` is sent. An event whose process ends
  is lost to the mount.
- "Show a reference as a link": `readlink` is denied (`fuse.ts:235`), a
  reference is printed as an address inside the row's JSON
  (`vfs.ts:501-513`), and no `row` query reads a row outside a listed view.
- A view with more rows than one window of 65,536 is an error, `EFBIG`
  (`vfs.ts:77-80`, `peer.ts:127-128`).
- Built as the rows say: resolve without creating, `home` as the key's
  identifier, `~root`, `~space`, and names from the `names` view, one event
  per write with an identifier, return after the outcome with a refusal or
  fault as an error (`vfs.ts:49-63, 230-273`), labels as an extended
  attribute, a read bound at `open`, and `EROFS` for edit, rename, delete,
  and attribute writes (`vfs.ts:294-309`, `fuse.ts:234-243`).
- Certainty: read the mount end to end.

#### IMPL-11. Module 24, the command line: a session cannot present a delegation chain

`runtime/cli/lib/row/client.ts:190-199` calls `authenticateSocket` with a key
and the server's identity. `SessionOptions`
(`runtime/row-client/src/host/transport.ts:20-28`) has no chain and no scope.
The row "Open a session from a key file" says the command presents a chain
where it holds one. The transition tool uses the same function, so it cannot
act under a delegation either. Certainty: read.

#### IMPL-12. LIFE-35, LIFE-36: the check is optional, and nothing confirms the target serves no other client

`runtime/transition/cli.ts:25-32, 47-49`: without `--verify` the run prints a
report with no check, in rehearsal and in cutover alike. The tool accepts any
pinned origin (`src/target.ts:67-81`) and does not test that the target is
empty or closed. LIFE-36 has the check run before the owner decides.
Certainty: read.

#### SPEC-1. LIFE-34 excludes all data written before labels existed, and says nothing of it

The one real copy examined has no label on any Topic or comment. Under the
last sentence of LIFE-34 the carry list is empty for such a deployment,
which makes "data is carried for a few kinds of pattern" untrue in practice.
The text should decide the case. Two candidate wordings:

- Keep the rule and say so in the section's first paragraph: "A document
  written with no label is not carried. A deployment whose data predates
  labels carries nothing unless the data is labeled in today's runtime
  before the stop of LIFE-36."
- Or admit a named class: "A carry map may name the class 'no label' for a
  kind. Its destination is a verb whose rows the rewritten pattern declares
  readable by no one beyond the members of the carried space, and the owner
  confirms the class per kind in the report." A source document with no
  label was readable by the members of its space, and the destination's
  readers are the carried members, so this is not the downgrade that B-140
  names. T-LIFE-6 changes with it.

#### SPEC-2. LIFE-77 and LIFE-35 do not say what a space with no access-control document is

The copy has no access-control document. LIFE-77 gives a carried member list
from the source and skips a space whose carried members hold no owner, so the
space is not carried, which the text does not state for this case. LIFE-35
needs each viewer's access in the source and has none. The text should say:
"A space whose source holds no member list is not carried" or name who
supplies the list (the operator at the prompt of LIFE-77).

#### SPEC-3. LIFE-35 and T-LIFE-5 contradict LIFE-28 and T-LIFE-5's own last sentence

The check compares views "for a stated set of viewers" with different
access, which needs a session as each viewer. T-LIFE-5 also says "The tool
holds a session of the transition principal and nothing else". The
implementation takes each viewer's private seed (`cli.ts:19-20, 47-49`,
`src/verify.ts:72-85`). For real people that means the operator holds their
keys. The text should say which: the viewers are principals made for the
rehearsal and granted for it, or the check after cutover reads only as the
transition principal and viewer access is checked in rehearsals alone.

#### SPEC-4. LIFE-77's space of addresses needs a pattern that exists for the transition, and leaves a standing owner

The rows are "each row readable by its person", written by another
principal. That needs a pattern with a verb that writes a row labeled for a
named principal, and no rewritten product pattern has one (the Home verb
`recordSpace` admits only the Home's owner). LIFE-27 does not list patterns,
and the plan's M11.4 says "a pattern gets no verb for its sake". The text
should say that this one pattern is part of the tool and removed with it.
It should also say what happens to the transition principal's key and its
`owner` role in that space after the run, since the space lists every
person's spaces.

#### SPEC-5. LIFE-77's one confirmation covers many grants, and SPACE-25 binds evidence to one event

LIFE-77: "the operator's confirmation at its prompt is the gesture" for all
the member lists. SPACE-25 evidence covers one verb's arguments, one nonce,
and one gesture time, on a surface "that showed the person every argument".
The text should say that one confirmation of the shown lists signs one
evidence per `grant`, each with its own nonce. Certainty: inferred from the
two texts; LABEL-25 not read.

#### TEST-1. T-LIFE-23 is tested only as a function over identity records

`runtime/transition/test/transition.test.ts:638-695` checks that a binding
verifies, an absent principal is `unbound`, a profile's control statement
verifies and is stable across runs, and five malformed bindings fail. Absent:
the bound person's session and reads in the social space, a created home
space, the rows of addresses and that no row is left for anyone else, the
person with no binding in no member relation, a session as the profile, the
tool's profile key found nowhere, a refused session with the earlier key
through the tool's target, a signed genesis and recorded `grant` per member,
the transition principal's single role, and a run with input closed making
no grant. Most of these cannot pass until IMPL-1.

#### TEST-2. T-LIFE-12 has no test

A branch search for `T-LIFE-12` outside `docs/` finds nothing. No test stops
today's runtime under load, refuses an event after the stop, resumes on
"no", or holds the new engine closed until "yes".

#### TEST-3. T-LIFE-5 runs on built fixtures, and the one real copy carried nothing

The fixtures are a hand-made `revision` table
(`transition.test.ts:54-154`, `src/load-probe.ts:52-104`). T-LIFE-5 asks for
copies of real spaces per kind. Three viewers are used
(`transition.test.ts:244`). Nothing asserts that the tool holds only the
transition principal's session, and it does not (SPEC-3).

#### TEST-4. The test named T-LIFE-6 checks a later edit; T-LIFE-6's cases sit in the T-LIFE-5 test

`transition.test.ts:522-602` checks that `verifyTransition` reports an edit
made after the run. The cases of T-LIFE-6 are in the test at lines 338-480:
a reference-shaped string stays text, `missing-label` and `unmapped-label`
are counted, an incompatible value does not stop the run, and the integer
and its text have different fingerprints. A link-shaped object in a text
field is left out as `incompatible` and not carried as data
(`src/maps.ts:161`), which LIFE-33 permits and LIFE-32's wording does not
describe.

#### TEST-5. The test named T-LIFE-7 checks failure injection; T-LIFE-7's cases are partly in the T-LIFE-5 test

`transition.test.ts:604-636` injects a failure at read, write, and verify
and checks the copy's digest. The row comparison is at lines 391-452: the
exported view's bytes equal those of a baseline store where the same key
sent the same arguments, a carried row and a later row by the same principal
have equal labels, and the next number is 3 after a carried 2. The
comparison is of an exported projection and of one principal, where
T-LIFE-7 says the rows a verb writes "for any client".

#### SILENT-1. A shipped pattern gained exports for the check

Commit `8775acf5c2` added the outputs `topics` and `comments`, with columns
`issuer` and `continuation`, to `git:patterns-row/apps/topics/ui.tsx:377-394`
so the rehearsal can compare fields. LIFE-35 reads "the rewritten pattern's
views" and does not say what happens when the pattern exports none that show
the carried fields. LIFE-27 does not list patterns.

#### SILENT-2. The catalog of (pattern, schema) to kind is the operator's file

LIFE-29 puts in the carry map "which source documents, identified by the
source pattern and its schema". The built-in maps hold no source identity;
the inventory's `catalog` does (`src/source.ts:38-43, 225-229`,
`README.md:99-113`).

#### SILENT-3. An entity whose reference was not carried is left out whole

LIFE-31 leaves out the reference. A comment whose topic was not carried is
skipped as `missing-reference` (`src/maps.ts:149-159`), because the verb
requires a topic.

#### SILENT-4. User-scope and session-scope documents are never carried

`src/source.ts:230-233`. LIFE-30 lists session state as not carried, and
LIFE-76 expects user-scope values to be carried with the bound identifier.
The tool reports them as `unsupported-scope`.

#### SILENT-5. The check reads the source with the inspector's reader and the access-control document

LIFE-35 says "read through today's runtime on the copy". `src/verify.ts:62,
99-103, 157-190` reads the copy through the state inspector's reconstruction
and the same field paths the writer used, and treats any role in the
access-control document as able to read. With only the `public` class this
gives the same answer; it would not for a labeled class.

#### SILENT-6. One retry on `busy`, then the entity is left behind

`src/target.ts:144-155`. The report's first run stopped at 100 topics on the
server's rate limit. LIFE-30 does not say whether a refusal for load is a
thing "it cannot carry".

#### SILENT-7. The mount fails a write whose outcome is undisclosed

`runtime/fuse/row-mount/vfs.ts:58-61`: `undisclosed` is `EACCES`, and `busy`
or `plan-changed` is `EAGAIN`. LIFE-73 names a committed outcome, a refusal,
and a fault. An undisclosed event may have committed.

#### SILENT-8. Row clients find the root through an HTTP route

The command line, the harness, and the mount request `/api/bootstrap` with
the session's token and take the first root instance, and use `resolve` only
where that route is absent (`runtime/cli/lib/row/client.ts:107-149`,
`runtime/cf-harness/src/row-adapter/session.ts:262-287`,
`runtime/fuse/row-mount/connection.ts:91-105`). Module 24 has them use
`resolve`.

#### SILENT-9. The inspector prints addresses under the authority `localhost`

`runtime/state-inspector/row/reader.ts:160-165`, when the operator gives no
address. A file does not hold its deployment, and LIFE-52 does not say what
authority an offline tool prints.

#### SILENT-10. The shell's location reserves a panel named `inspector`, and the join link holds the address in a query parameter

`runtime/shell/src/row/location.ts:14` and `join-link.ts:107`. Module 24
marks the engine's counts and traces in the page as not served, and the
panel has no content in the export. ADDR-21's "one percent-encoded
component" is met by a query parameter.

### Rows marked `Not served`: does the surface do it another way?

No such case found. The command line refuses a space written as a name
(`address.ts:16-24`) and has no write by address. The mount returns `EROFS`
for edit, rename, delete, create, and attribute writes. The inspector takes
a path only, writes to a private copy, and drops columns named for secrets
(`reader.ts:110-112`). The harness has no cancel. The shell's guest channel
passes fields and verbs only; the `navigate` call in
`update-controller.ts:86-94` comes from the embedding host, not a pattern.

### Not reached

- LIFE-26 and LIFE-37: procedure, no code to read.
- LIFE-36 on today's runtime: whether it can stop admitting for every space
  and drain; no code located.
- LIFE-33: confirmed the fingerprint is `hashOf` over the reconstructed
  value (`runtime/state-inspector/fingerprint.ts:56-64`); did not verify
  that the reader accepts every value the store can hold.
- T-LIFE-12's last clause (the core exports no call that writes rows except
  through an event) and LIFE-27 for the core, kernel, store, and protocol:
  only searched the core for Ed25519 and binding handling, and found it
  reserved and refused (`runtime/core/identity/src/lib.rs:80, 233`).
- LIFE-53: the commands that check a pattern and run the census were not
  located.
- LIFE-51 and LIFE-74 beyond the report's section names; the assertions of
  `inspector.test.ts`, `row-mount.test.ts`, `live.test.ts`, and the harness
  tests.
- T-LIFE-11 and T-LIFE-21 (no test carries either name).
- `git:runtime/lib-shell/src/row/` (device identity, confirmation, reload)
  and the engine client in `runtime/row-client`, which hold most of the
  shell's column.
- Module 24's columns for CFS and Loom, Weaver, Web Weaver, and services
  outside a space: no code for them is in the export.
- The server side of `save` (`condition`, `check`, branches) and of
  `/api/bootstrap`.
