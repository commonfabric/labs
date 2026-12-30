# M8.10 Chat Extensions in Chrome

**The local demo is playable. T-VERIFY-5 remains incomplete in both profiles.**
In the captured runs, Chrome 159.0.8154.58 used the browser Wasm core to vote
through Planner. In the second run, Bea also voted through the first Poll in
Chat and Ada completed a Task through Chat.

[Captured JSONL](./records.jsonl) contains two signed browser runs, then the
discovery and result records from the temporary demo. The runs identify the base
revision and mark the worktree modified. They include the effective settings,
Chrome version, plan hashes, catalog snapshot, named reads, DOM, receipts and
transfer totals. The instance snapshot precedes the draft probes. The addresses,
principal IDs, labels and canaries are specific to each run. The records contain
no signing keys.

## Reproduction

Build the worktree's debug binary and matching assets from the repository root.

```sh
(cd runtime/core && cargo build --locked --bin cf)
deno task row-assets
deno test -A --frozen runtime/client/test/chat-extensions/
```

`CF_RELEASE_DIR` can select another binary directory with sibling `row-assets`.
The harness varies `release_by_gesture`. Both runs check that the listing omits
a summary lacking evidence only if its provider allows it. Each run starts a
fresh signed deployment on 8381 and four loopback relays on 8382–8385. Ada owns
the space. Bea, Cy and Dan are writers. Garden includes all four. Lunch excludes
Dan. Bea's relay applies 30, 60, 90 or 120 ms of transport delay during the
editor control and subsequent steps.

Each Chrome context authenticates directory and engine connections. Signed saves
grow the catalog from one lineage to 22 while preserving Chat's hash. The test
uses IDs from the compiler lock. For UI reads it delivers the checked first
frame to a cold Wasm core, ticks it, applies the resulting DOM changes and sends
clicks back through that core and the authenticated engine. The probe gives each
event a fresh retry ID because cold cores restart their ordinal. Most
observations use fresh subscriptions. Only the stated live delta checks
demonstrate updates on a retained subscription.

## Results

In the captured records, off and on mean that both `release_by_gesture` and
`skip_for_integrity` are false or both are true, respectively. The recorded runs
read them back from `/api/composition-policy`. No live gesture release was
exercised.

A partial result covers only the checks in its row. Blocked means the probe
stopped before the distinguishing action. Only a pass meets the full case.

| Case    | Off     | On      | Browser evidence and remaining conditions                                                                                                                                                                                                                                                                           |
| ------- | ------- | ------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| K1      | Partial | Partial | Planner creates a Poll, Ada votes Soup through Planner and posts twice. Off refuses populated Chat, so Bea uses the direct Poll verb. On shows two Salad controls. Bea votes through the first, both messages and Planner show one vote each, and Bea posts Lunch on Friday. Poster attribution remains unverified. |
| K2      | Partial | Partial | Cy finishes the first Task directly and Bea observes done. Only Ada gets the Task UI in this setup. The two open viewer sessions and Cy's mounted click remain unverified.                                                                                                                                          |
| K3      | Partial | Pass    | The first Task is done while the second reads false. On shows both states together, Ada's mounted Mark done targets the second ID, and Bea observes its new value.                                                                                                                                                  |
| K4      | Partial | Partial | Cy cannot read the private Poll summary. A readable Poll shows Cy tallies without buttons and refuses a vote. Private occurrence fallback remains unverified.                                                                                                                                                       |
| R1      | Partial | Partial | Installing Offer help twice and installing Co-sign and Quote commits. A Poll in the team slot is rejected. On shows one of each choice per message. The open two-viewer and Garden picker checks remain incomplete.                                                                                                 |
| R2      | Blocked | Partial | Ada opens four distinct instances through Chat, including two Offer help drafts. Bea sees no draft controls. Cancel is refused in Lunch. Private text entry and publication remain unverified.                                                                                                                      |
| R3      | Blocked | Blocked | Sign returns a policy refusal. No published reaction reaches a second participant.                                                                                                                                                                                                                                  |
| R4      | Blocked | Blocked | Garden is bound. Bea and Cy sign only a fixture disclosure. There is no live adoption or reference release.                                                                                                                                                                                                         |
| R5      | Partial | Partial | Bea's Installer call and Dan's Lunch post are refused. No passed reference is exercised.                                                                                                                                                                                                                            |
| S1      | Partial | Partial | Standalone readers see Comment and Stamp. Posting Note commits but the mixed listing refuses. There is no mounted shared typing check.                                                                                                                                                                              |
| S2      | Blocked | Blocked | Comment without a selection returns Select words and enter a comment. Only the separate editor control exercises partial deletion.                                                                                                                                                                                  |
| S3      | Blocked | Blocked | Quote is installed. No anchored quotation is published.                                                                                                                                                                                                                                                             |
| S4      | Partial | Partial | Cy's stamp commits and Bea observes activity 1. No simultaneous typing in the survey Note.                                                                                                                                                                                                                          |
| S5      | Partial | Partial | On the restricted Note, Ada and Bea see the controls. Cy's UI and stamp are refused. Bea observes activity 0. Presence and anchor visibility remain unverified.                                                                                                                                                     |
| W0      | Partial | Partial | Small mixed corpus only.                                                                                                                                                                                                                                                                                            |
| W1      | Blocked | Blocked | No per-kind evaluation counts.                                                                                                                                                                                                                                                                                      |
| W2      | Partial | Partial | Text, Poll, Task, Checklist and Sticker have readable results. The full mixed fallback order remains unverified.                                                                                                                                                                                                    |
| W3      | Partial | Partial | Document and Link reflect the rename. No four-source ordering check.                                                                                                                                                                                                                                                |
| W4      | Partial | Partial | Votes, completion and a Checklist toggle commit. Bea reads 1 of 2 done. The full mixed workload remains incomplete.                                                                                                                                                                                                 |
| W5      | Partial | Partial | Secret is visible to Ada and Bea and withheld from Cy. On renders the mixed window through Checklist. Note and Announcement still encounter refusals.                                                                                                                                                               |
| W6      | Blocked | Blocked | No at-size window or measured work bound.                                                                                                                                                                                                                                                                           |
| Sticker | Partial | Partial | All three Lunch participants render ★ standalone. On also renders it inside Ada's Chat.                                                                                                                                                                                                                             |

The Document regression passes in both profiles. Bea sees Lunch before the
rename, Lunch plans on a new subscription and after reload, and Friday lunch
plans as a delta on the existing Link subscription. A second Poll can use the
first Poll's choice rows with zero votes of its own. A Chat handle or a wider
reader list is refused for that borrow.

## Boundaries

- The directory releases checked child views and their plans for visible
  application and member slots. The browser keeps separate mount identities for
  repeated occurrences and routes gestures through the verified bindings. The
  directory checks the provider again for writes. A refused child sink
  contributes no content or event target. For example, the Image post can leave
  its slot empty while the neighboring bodies still render.
- The integrity listing requires permission to omit an insufficiently certified
  member. A strict provider such as Note prevents omission. Protected annotation
  ranges stay withheld from the component. The Announcement probe supplies plain
  words without the required ModeratorAuthored evidence. Its summary is refused.
- TaskList with an explicit empty member collection renders three sort controls.
  WhisperSender with its chat and recipient bindings is created. The protected
  send combines creation and forwarding. The directory does not commit that
  combination and the probe receives a policy refusal.
- The writer persists the captured publish endpoint against the opening session
  and statement. Publication requires admitting the child change and bound owner
  update together. The directory does not implement that transaction. The live
  Review request identifies a space and verb. It cannot bind the occurrence and
  destination required by the native confirmation. No fixture is counted as live
  release.
- The independent shared-note control reaches version 12. Deleting the suffix
  leaves `please bring along` highlighted. Removing the rest collapses it. This
  records the observed DATA-84 behavior and leaves the partial-delete ruling
  open. The private Offer help and Quote editors are withheld. A refused Sign or
  missing Note selection cannot establish DATA-67's private PerSession to shared
  write decision.
- Cy's recorded frames contain none of the three literal canaries for the
  secret, assignee note and isolated comment. This checks only those strings.
  Transfer totals include repeated reads. Storage and work counters are null.

## Local demo

Against a disposable deployment, run

```sh
deno run -A --frozen runtime/client/test/chat-extensions/deploy-demo.ts \
  --server http://127.0.0.1:8388 --key "$OWNER_KEY"
```

The creator seed stays in Deno. An intercepted page on loopback port 8389 loads
the browser bundle and the worktree's Wasm binary unless `ROW_ASSETS` selects
another asset directory. The temporary owner-only demo exited 0 with
`playable: true`. The Planner vote and post committed. Chat showed
`Soup leads, 1 to 0`. Each of Offer help, Co-sign and Quote opened and cancelled
through the DOM. Cancelling removed the draft controls. There were no Core ABI
call failures.

| Surface           | First-paint bytes | Wasm edits |
| ----------------- | ----------------: | ---------: |
| Empty Chat        |               984 |          7 |
| Empty Planner     |               636 |          3 |
| Populated Planner |             2,091 |         23 |
| Linked Poll       |             1,242 |         18 |
| Populated Chat    |             4,866 |         50 |

The layout build measured 429,720 gzip bytes, up 6,055 from 423,665 on the base
revision. Both exceed the unchanged 250,000-byte ceiling.
