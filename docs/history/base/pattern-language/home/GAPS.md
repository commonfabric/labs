---
status: historical
created: 2026-12-20
archived: 2026-12-25
reason: "Record of an early port; the pattern in patterns/ and its tests replaced it."
---

# Home fidelity on the runtime

## Wave 30 polymorphism and fidelity scorecard

| Surface                    | Verdict          | Evidence                                                                                                                                                                                                                                                |
| -------------------------- | ---------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Native plans               | Pass             | Home, InboxNotice, NoteCard, SpaceDetails and TaskCard verify. The stock shell installs all five.                                                                                                                                                       |
| Open `InstanceRef<Piece>`  | Partial          | Three probe plans verify and Preview resolves Note's dynamic view. Native first delivery fails. Home uses the linked NoteCard and TaskCard previews.                                                                                                    |
| Bound UI actions           | Pass             | Six service verbs remain public. The verifier checks that `toggleTask` and `createPiece` are bound and absent from the verb table. A second owner session sees task completion, reopening and note creation live.                                       |
| Owner and visitor          | Pass             | HTTP 200 in five sessions for two signers. The visitor sees only “Home unavailable” during edits and on return.                                                                                                                                         |
| Spaces                     | Pass             | Open and close, complete and reopen, create a task and a note, add a label with Enter, remove it and edit the default URL.                                                                                                                              |
| Favorites and Profile      | Pass             | Add, tag, reorder and remove favorites. Retire, restore, select and create profiles.                                                                                                                                                                    |
| Self, Agent runs and Chats | Pass for fixture | Append a journal entry, inspect a run status and find a saved room.                                                                                                                                                                                     |
| Social spaces              | Pass             | Trimmed case-insensitive name, DID and host searches, no matches, clearing, kind and membership filters, archive and restore. The catalog fits at 390 px.                                                                                               |
| Presentation               | Pass             | Computed tab styles include a variable-backed accent, pointer cursor, solid border, shadow, box-shadow transition and system font. [Spaces](https://github.com/commonfabric/labs/blob/e588b854da296abc45cdb14a04e92af3c2687687/base/pattern-language/home/test/spaces.png) and [Social spaces](https://github.com/commonfabric/labs/blob/e588b854da296abc45cdb14a04e92af3c2687687/base/pattern-language/home/test/catalog.png) show the rendered cards, SVG, badges and navigation. |

The [Chrome test](https://github.com/commonfabric/labs/blob/e588b854da296abc45cdb14a04e92af3c2687687/base/pattern-language/home/test/browser.ts) records 48 committed gestures across all
seven tabs in Chrome 159.0.8154.58. All five sockets stay connected with zero
console, page or socket errors. The returning owner sees the saved URL and new
note with empty drafts. The test also checks visitor controls and samples
initial and live deliveries for private strings. This covers the fixture and
does not prove general noninterference.

## Owner and visitor data

- The native manifest selects `entry#Home.[UI]` (view `2915667419`). The browser
  installs the linked files with the root in the same lineage.
- The public owner field selects the branch. The host supplies one private
  `directory` header, including for an otherwise empty Home. Its mapped view
  puts collection counts and searches behind the owner branch. A root query that
  computes these aggregates can be refused before the visitor message renders.
  Keep the header and the data rows private. The fixture loader uses
  `singleton: false` to install labeled collection occurrences.
- The default profile and app URL are private per-user preferences. Tabs,
  filters and drafts are private per-session fields. Each editor writes one
  field. Enter adds a local label from the current draft.

## Native verification and open delivery

The [verifier](https://github.com/commonfabric/labs/blob/e588b854da296abc45cdb14a04e92af3c2687687/base/pattern-language/home/test/verify.rs) compares independently compiled bytes against the
CLI output and `--check-lock` replay, checks leaf hashes and calls
`verify_plan_with_imports` on Home. All 51 flow decisions defer to execution.
The root hash is
`7131c8d0faeaabdc4b5f9bedfd6ecf9b1dba97d9ad7b769781d9ce80097c99df`.

The [open probe](https://github.com/commonfabric/labs/blob/e588b854da296abc45cdb14a04e92af3c2687687/base/pattern-language/home/test/open.tsx) creates a Note with title and summary, passes it
to Preview as an `InstanceRef<Piece>` and mounts `{s.item}`. Directory, Preview
and Note verify. Preview resolves Note view `3129204929`. The root is
`56f27607d0117400af92205cee50dcfd82759660ca3d6ec444a99ede93143ddb`.

The [delivery diagnostic](https://github.com/commonfabric/labs/blob/e588b854da296abc45cdb14a04e92af3c2687687/base/pattern-language/home/test/delivery.ts) obtains the rows from the stock
server, then requests rendered changes over the same socket. The server logs

```text
Execution refused phase=delivery step=first_views plan=56f27607d011 view=290460648 error=InvalidInput
```

The stock client's `resolveFirst` also fails on the rows at
`runtime/client/src/boot/assets.ts:227` with `Core ABI call failed`, cause
`invalid_arguments`. Chrome navigation to this separate probe fails with
`net::ERR_HTTP_RESPONSE_CODE_FAILURE`. These diagnostics are separate from the
five-plan Home run.

## Reproduction

Run from the repository root with Deno, the pinned Rust toolchain, cached
crates, the Wasm target and Chrome. The FabriChat smoke test prepares the stock
browser Wasm in the shared scratch directory. Both Chrome tests use
`--use-mock-keychain --password-store=basic`.

```sh
h=base/pattern-language/home
chat=base/pattern-language/fabrichat
bash "$chat/run.sh" browser read
work="$PWD/$chat/.work"
export CARGO_TARGET_DIR="$work/target" TMPDIR="$work" PATH="$work/bin:$PATH"
bash "$h/test/verify.sh"
deno run -A --frozen runtime/client/scripts/build-browser.ts \
  "$PWD/$h/main.tsx" "$work/home" \
  --bootstrap "$PWD/$h/test/fixture.json"
deno run -A --frozen "$h/test/browser.ts" "$work/home"
```

To reproduce the open delivery refusal, continue in the same shell. The last
command exits nonzero while first delivery fails. Remove the generated `.work`
directory after testing.

```sh
deno run -A --frozen runtime/client/scripts/build-browser.ts \
  "$PWD/$h/test/open.tsx" "$work/open"
deno run -A --frozen "$h/test/delivery.ts" "$work/open" \
  "$CARGO_TARGET_DIR/debug/commonfabric-row-server"
```

## Remaining boundaries

- **Host authority.** A local label cannot provision a space. DIDs and receipts
  are fixture data. Cross-space grants, trusted inbox replacement, verified
  deletion, identity discovery and migration require host integration. The inbox
  warning is informational.
- **Production services.** Favorites have one local tag. Profiles are local
  names. The journal stores text and time. Runs and chats are indexes without a
  runner, transcript transport or the production Home manager contracts.
