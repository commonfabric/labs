# M8.10 Chat Extensions in Chrome

**T-VERIFY-5 is incomplete under both profiles.** The browser test passes the
individual checks below. The demo creates a live space, installs three
reactions, votes and posts. It exits 1 with `playable: false` because neither
populated parent mounts. A successful write receipt, checked rows, rendered
controls and an interaction through those controls are separate observations.

[Captured JSONL](./records.jsonl) contains the two browser records followed by
the discovery and result records from the local demo. The browser records
include the revision, configured settings, Chrome version, plan hashes, instance
IDs, named reads, DOM observations, rejected operations and transfer totals. The
records identify the base revision and mark the working tree modified. The
tested source tree before adding this report and the JSONL is
`51d59372131145af7dd90e9bf6676e257edd119b`. Random labels, canaries, principal
IDs and plan lineages vary by run. No signing keys are recorded.

## Reproduction

Build the worktree's debug `cf-row` and matching browser assets. From the
repository root run

```sh
(cd runtime/core && cargo build -p commonfabric-core-cf-row)
deno task row-assets
deno test -A --frozen runtime/row-client/test/chat-extensions/
```

`CF_ROW_RELEASE_DIR` can select another directory containing the executable. The
browser harness uses its sibling `row-assets`. It starts a fresh signed
deployment on 8381 for each profile and four loopback relays on 8382–8385. Ada
owns the space. Bea, Cy and Dan are writers. Garden includes all four. Lunch
excludes Dan. Bea's relay varies the transport delay by 30, 60, 90 or 120 ms
during the editor control and the remaining steps.

Each Chrome context authenticates a directory and an engine connection. The test
installs the survey source through signed saves. Chat imports only its
interfaces. Its hash stays unchanged as the catalog grows from 1 to 22 entries,
including a Helpers provider and an independent Publisher that imports Co-sign
and Quote. The test uses the compiler lock's input, relation and field IDs.
Calls go through exported verbs. It checks initial DOM with the row-client
renderer and independently delivers each cold UI baseline to the Wasm core. The
survey test does not drive gestures through nested DOM controls.

## Results

Both booleans default to false. The test writes both to the deployment and reads
them back at `/api/composition-policy`. **Off** means both false and **on**
means both true. The integrity setting affects a listing that requests skip. The
gesture setting reaches the directory configuration. No live reference release
is implemented or claimed. The records mark `gesture_release_exercised` false.

A partial result covers only the stated checks. A blocked result stops before
the scenario's distinguishing interaction. Neither counts as a full pass.

| Case    | Off     | On      | Live evidence and missing condition                                                                                                                                                                                                                                       |
| ------- | ------- | ------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| K1      | Partial | Partial | Planner creates a Poll and posts the same handle twice. Ada and Bea vote directly on that child. Off refuses the populated Chat UI. On releases two matching handles and the changed tally. Bea also posts Text. No vote through a message mount or poster check.         |
| K2      | Partial | Partial | Task compiles after Chat. Ada sees Mark done. Cy's direct finish commits and Bea reads done. Bea and Cy receive UI refusal on the standalone Task. No nested control.                                                                                                     |
| K3      | Partial | Partial | The second Task reads false while the first reads true. Both posts commit. Their mounted state is unverified.                                                                                                                                                             |
| K4      | Partial | Partial | A second Planner Poll is private. Cy's summary is refused. A readable Poll shows Cy tallies without buttons and returns `Vote refused.` on a vote. The private occurrence's fallback is unverified.                                                                       |
| R1      | Partial | Partial | Ada installs Offer help bound to Helpers twice. A Poll in the team slot is rejected. Publisher installs Co-sign and Quote. No picker count or visible deduplication check.                                                                                                |
| R2      | Blocked | Blocked | No mounted entry and message pair for opening drafts. Standalone reaction creations without a captured publish verb are rejected as invalid.                                                                                                                              |
| R3      | Blocked | Blocked | No published reaction or second participant's interaction.                                                                                                                                                                                                                |
| R4      | Blocked | Blocked | Garden is a bound destination. The separate review control signs a fixture disclosure. No live adoption, release or Dan disclosure check.                                                                                                                                 |
| R5      | Partial | Partial | Bea's direct Installer call is refused by policy. Dan's Lunch post returns `Join this chat first.` No passed reference.                                                                                                                                                   |
| S1      | Blocked | Blocked | Survey Note creation and posting commit. Note UI returns `refusal / not-found`. No mounted editor.                                                                                                                                                                        |
| S2      | Blocked | Blocked | The live comment handler returns `Select words and enter a comment.` The independent shared-note control checks prefix retention and complete collapse.                                                                                                                   |
| S3      | Blocked | Blocked | Quote installation commits. No anchored reaction.                                                                                                                                                                                                                         |
| S4      | Partial | Partial | Cy's stamp commits and Bea observes activity 1. There is no simultaneous typing in the survey Note.                                                                                                                                                                       |
| S5      | Partial | Partial | Cy's stamp on the restricted Note returns `Stamp refused.` Bea observes activity 0. UI refusal also affects readers, so it cannot establish selective visibility.                                                                                                         |
| W0      | Partial | Partial | Small mixed corpus only. The full data set and per-read work counts are missing.                                                                                                                                                                                          |
| W1      | Blocked | Blocked | No per-kind evaluation counts.                                                                                                                                                                                                                                            |
| W2      | Partial | Partial | Standalone Text, Poll, Task, Checklist and Sticker produce readable results. The mixed fallback order is unverified.                                                                                                                                                      |
| W3      | Partial | Partial | Document and Link reflect a committed rename. No full four-source ordering check.                                                                                                                                                                                         |
| W4      | Partial | Partial | Votes, completion and a Checklist toggle commit. Bea reads `1 of 2 done`. No dispatch from the mixed list.                                                                                                                                                                |
| W5      | Partial | Partial | Secret is readable to Ada and Bea and refused to Cy. Off refuses the first populated Chat read. On releases checked summaries through Checklist. Note then prevents a complete read. Announcement summary is refused. Whisper and TaskList creation attempts are invalid. |
| W6      | Blocked | Blocked | No at-size window or measured work bound.                                                                                                                                                                                                                                 |
| Sticker | Partial | Partial | Compiled after Chat. All three Lunch participants render ★ standalone. The post commits. No mounted Sticker in Chat.                                                                                                                                                      |

The **Document regression passes** in both profiles. Bea reads Lunch, Ada
renames it to Lunch plans, and Bea sees Lunch plans on a fresh subscription and
after a page reload with new connections. Link also reads Lunch plans. After Ada
renames the document again, Bea receives Friday lunch plans as a delta on the
existing Link subscription. A second Poll can use the first Poll's choice rows
with zero votes of its own. A Chat handle or a wider reader list is refused for
that borrow. The separate server wire test for FabriChat covers explicit empty
attachments and a second reader.

## Boundaries

- A per-row Chat application needs collection and verb captures. The browser
  snapshot lacks those bindings. Planner's member slot needs a resolvable
  provider and its view state. The checked first responses contain zero paint
  bytes for both populated parents. Cold Wasm delivery succeeds and the first
  tick fails with `Error: Core ABI call failed`. The directory cannot deliver a
  working picker or publish capture from those parents. The live review request
  carries a space and verb but lacks the occurrence and destination required by
  the native confirmation.
- The separate shared-note editor reaches version 12. Deleting the suffix leaves
  `please bring along` highlighted. Removing the rest collapses it. This records
  the observed DATA-84 behavior. Survey S2 stops before that distinction.
  Neither the survey comment's missing selection nor an unopened Offer help or
  Quote draft establishes the DATA-67 private-to-shared write decision. No CFC
  refusal is overridden.
- Cy's recorded frames contain none of the three literal canaries for the
  secret, the assignee note and the isolated comment. This checks those strings
  only. Transfer totals cover the probe connections and include repeated reads.
  The isolated editor records event sizes separately. Missing storage and
  per-window counters are null.

## Local demo

Against a disposable deployment with both settings on, run

```sh
deno run -A --frozen runtime/row-client/test/chat-extensions/deploy-demo.ts \
  --server http://127.0.0.1:8388 --key "$OWNER_KEY"
```

The key is the creator's raw seed or hex file. The helper uses the worktree Wasm
binary unless `ROW_ASSETS` selects another asset directory. The captured run
reports 984, 636 and 1242 first-paint bytes for empty Chat, empty Planner and
the linked Poll. The posted summary is `Soup leads, 1 to 0`. Both populated
parents fail the cold render check. The recorded local address was temporary.
