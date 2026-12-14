# M8.10 Chat Extensions browser coverage

**T-VERIFY-5 is blocked.** A green run means the boundary assertions and
isolated controls passed. No K, R, S or W scenario has a complete browser pass.
The tests check the specific failures below so that a change in server behavior
requires revisiting the corresponding scenario.

## Run

From the repository root, use a prebuilt `cf-row` with the in-process compiler
and matching `../row-assets/commonfabric_core_wasm.wasm` relative to its
directory. Set `CF_ROW_RELEASE_DIR` to that executable directory. The default is
the sibling checkout `compiled-row-v2/runtime/core/target/debug`. The suite
needs installed Chrome and free loopback ports 8381 through 8385.

```sh
deno test -A --frozen runtime/row-client/test/chat-extensions/
```

Each requested profile gets a fresh deployment and four Chrome contexts. Ada
owns the space. Bea, Cy and Dan are writers. Chat's participant and installer
inputs specify the narrower room roles. Each page authenticates its own
ML-DSA-65 identity through its own relay. Each keeps one directory connection
and one browser engine connection through the last installation. The test checks
for extra navigations, connections and browser errors.

The server rejects both `release_by_gesture` and `skip_for_integrity` as unknown
configuration fields. The suite checks the pair and each field individually for
both boolean values. Both subsequent deployments **use server defaults**. The
requested values are recorded separately from the unknown effective values.
Neither policy comparison has run.

## First blocked operation

The signed Chat save commits. Before any other install, Ada attempts Lunch as
root with three participants and Garden with four. Lunch allows Ada to install
and Garden allows Bea. Both creations return `rejected / invalid`. An empty
array for Lunch's destinations also fails. The instance catalog is empty and
authenticated bootstrap returns HTTP 404 with an empty body for each viewer. The
sessions are open on the directory only.

The compiler lowers a non-default row collection such as Chat's `destinations`
or Poll's `choices` to a collection reference
(`runtime/core/compiler/src/lower/schema.rs`). The directory accepts literals
and links to visible stored fields
(`runtime/core/server/src/directory/admin.rs`). A literal array cannot fill the
reference slot (`compatible` in
`runtime/core/exec/src/space_instance/admin.rs`). There is no provider for
either collection in the fresh space. The wire refusal does not identify an
individual field. The suite never edits the survey, supplies a fabricated
reference or writes a store row.

## Scenario evidence

The suite installs the 20 survey roots separately through signed saves. It
compares the catalog's Chat hash before and after, checks all 20 hashes and
lineages, verifies Chat's imports and two local links, and checks its source for
concrete extension names. These checks would miss an indirect dispatch table.
They establish independence from these named providers. They do not establish
that a window dispatches open kinds correctly.

| Conditions | Checked in Chrome                                                                                                                                                                                                          | Still blocked                                                                                                                                                             |
| ---------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| K1, K4     | Both Poll rosters fail creation without a choices provider. Planner links Poll. Bea creates Text. Its summary subscription returns `not-found`.                                                                            | Planner post twice, message and poll identity, live voting, private tallies, availability and vote authorization.                                                         |
| K2, K3     | After session startup Ada creates two distinct Tasks. Both UI subscriptions and Cy's finish calls return `not-found`.                                                                                                      | Arrival in Lunch, completion in both views and independent completion state.                                                                                              |
| R1–R3      | Installer links OfferHelp. CoSign installs separately. The instance catalog stays unchanged through the shell control.                                                                                                     | No Helpers binding, picker, duplicate install, drafts, publication, cancellation, acceptance or signing through a room.                                                   |
| R4, R5     | Bea and Cy exercise the isolated review below.                                                                                                                                                                             | No published offer or destination control. No reviewed installation, duplicate confirmation, Dan visibility comparison or Cy installation refusal.                        |
| S1, S2     | Two Note instances commit with different reader sets. A string supplied as initial collaborative text fails creation. UI subscriptions and Bea's comment calls return `not-found`. The separate editor control below runs. | Live Note delivery, search, activity, committed batches, real Note comment publication and stored presence cleanup.                                                       |
| S3, S4     | Quote compiles separately. Cy's Stamp calls return `not-found`.                                                                                                                                                            | Published cross-instance anchors, refusal on Text, concurrent handler edit, authorship and position tracking.                                                             |
| S5         | Cy receives an empty 404 for the separate private editor space. His probe frames contain no literal Secret or Task canary or control comment in UTF-8 or UTF-16.                                                           | No mounted private Note. No paired comparison of text, offsets, presence, traffic, reconnects or counts. Absence of literals is insufficient evidence of confidentiality. |
| W0–W2      | Signed catalog reads and per-viewer WebSocket transfers. Image creation succeeds and UI subscription returns `not-found`.                                                                                                  | The 1,000 and 10,000 message sets, per-kind evaluation, fallback, order, scrolling, active list and repeat reads.                                                         |
| W3         | Bea reads Document title `Lunch`. Ada's rename to `Lunch plans` commits. A fresh subscription by Bea still reads `Lunch`.                                                                                                  | The title result is a finding. Check the seed overlay in `bind_inputs` in the server's directory application. No Link, override or lookup bound is verified.              |
| W4, W5     | Task verbs and Secret summary attempts fail at dispatch.                                                                                                                                                                   | Session and user flags, row identity, pins, evidence, mixed-label sorts, listing, omissions, aggregates and paired comparisons.                                           |
| W6         | Sticker installs last and creates a distinct instance. UI subscription returns `not-found`. Chat's hash stays unchanged.                                                                                                   | No delivery at size, live render, incremental evaluation, announcement line or Feature check.                                                                             |

### Isolated controls

- The real shell `confirmAction` opens a modal in Chrome's top layer. A fixture
  `ReviewBook` supplies the disclosure for Offer help and Garden. The test
  checks both displayed values, cancel, changing either displayed value, and the
  signed payload's nonce, owning row, plan and disclosure digest. No adoption
  event reaches the server.
- Ada and Bea open the separate `patterns-row/apps/shared-note` source in a
  private space with the prebuilt Wasm core. Bea's outbound chunks incur 30, 90,
  60 and 120 ms delays in rotation. Holding one sender until an observed
  transition demonstrates local typing before acknowledgement. Browser mutations
  and receipts drive progress. The test checks typing at the same offset and on
  different lines, convergence, remote carets, selection during an outstanding
  edit, comment ranges and disappearance of Bea's caret on close.
- DATA-84 preserves the prefix `please bring along` (including the final space)
  after deleting `a blanket`. Deleting the remaining span collapses the
  highlight. Module 16 S2 describes collapse after the first deletion. The
  control checks both steps. The survey's private selection and draft still need
  a ruling for publication to a wider audience. The native `WriteRefused`
  finding in
  [NEEDS.md](../../../../base/pattern-language/survey/chat-extensions/NEEDS.md)
  also affects reasoning about OfferHelp, Quote and `openHere`. The browser hits
  the earlier dispatch boundary. LABEL-94 supplies no general release.

## Records and demo helper

Each JSON record sets `conformant` to false. It names the checkout revision,
server and compiler versions, identities, committed plans and instances,
refusals, requested profiles, controls and missing counts. Transfer counts cover
inbound WebSocket payloads for the directory and engine probes. First-row and
delta bytes are encoded payload sizes. Catalog row counts are from decoded
reads. Editor event sizes are outbound bytes. W per-read counts and S durable
rows and bytes per edit remain null. No passes are inferred.

```sh
deno run -A --frozen runtime/row-client/test/chat-extensions/deploy-demo.ts \
  --server "$SERVER" --key "$OWNER_KEY"
```

**Use a disposable deployment.** This command persists a new owner-only space
and a signed catalog on every invocation. It accepts an HTTP or WebSocket origin
and a raw 32-byte or hexadecimal seed file. Set `CF_ROW_DEPLOYMENT` to pin the
expected deployment DID. The helper prints the address, plan identifiers and
Chat receipt, reports `playable: false` and exits nonzero. It leaves the catalog
in place. A playable demo still needs creation of the collection providers, room
composition and live reaction bindings through supported operations.
