# Part 2 integration tracker

At `d2f390f7cc`, **seven files reached the shipped Home UI in Chrome**. All 16
cases in those files stopped at the first Profile click. Two more files stopped
during pattern installation. No existing pattern integration file passed. The
separate harness check passed on both local reruns.

| Result                         | Original 145 | All top-level files |
| ------------------------------ | -----------: | ------------------: |
| passes-unchanged               |            0 |                   0 |
| passes-setup-only              |            0 |                   0 |
| needs-step-or-assertion-change |            7 |                   7 |
| fails                          |            2 |                   2 |
| not-run                        |          136 |                 137 |
| Total                          |          145 |                 146 |

The direct glob `patterns/integration/*.test.ts` has 146 tracked matches.
Comparing it with `3c7fddc644^` gives exactly one additional path,
`delay-proxy.test.ts`. The table includes it. Two nested files are outside the
glob. `controls/transport.test.ts` checks a transport control and
`reload/default-app-notebook.test.ts` belongs to the separate reload suite.
Neither ran.

## Findings

### Profile tab mismatch

In every Home case the key-file dialog completed, the linked principal matched
the generated row key, and the requested root rendered **My Spaces**. The first
unchanged click reported

```text
error: Error: Timed out waiting for cf-tab[value="profile"] to be clickable. Last probe:
```

The probe found zero matching elements.
[Home](../../patterns-row/system/home/main.tsx) renders an ordinary button with
a span labeled Profile under `nav[aria-label="Home"]`. The existing
[click helper](./cfc-browser-helpers.ts) also requires
`globalThis.commonfabric.viewSettled` before locating its target. The row page
supplies neither that hook nor a `cf-tab`. The independent setup test clicked
the visible button and observed **No profiles yet.** That distinguishes a
missing selector and settlement API from a failed sign-in.

The seven files need the product to support those contracts or an owner decision
on the steps. No substitute selector, shell globals, or fake cells were
installed. No profile creation, inbox, durability, room, or reaction assertion
beyond this click was reached. The three Home-to-FabriChat files therefore tell
us nothing about the chat UI.

### Root installation rejected

The two edited suites branch only in setup. Both create a space, grant the other
participants writer access, and save the row source. The next command,
`cf-row instantiate SPACE LINEAGE --root`, exits 4 with
`"status":"rejected","class":"invalid","detail":null` (fields shown in logical
order). The test bodies never start. FabriChat's failure-only diagnostic reader
requires a legacy result cell and reports that it is unavailable in row mode.

The [input check](../../runtime/core/exec/src/space_instance/admin.rs#L1216)
rejects an omitted input without a wish, default, or private column binding. The
[compiler](../../runtime/core/compiler/src/lower/schema.rs#L878) records
optionality separately from defaults and passes that default to the input
definition. [Lunch Poll](../../patterns-row/apps/lunch-poll/main.tsx#L74) has
optional profile, host and editing references.
[FabriChat](../../patterns-row/system/fabrichat/rows.tsx) has optional thread,
quote, picked, editing and pending references. The generated locks list these
inputs. Empty bindings fail, and supplying JSON null for these references also
failed in CLI probes. The
[CLI binding decoder](../../runtime/core/client/src/values.rs) maps null to
unit. It cannot supply those row references as scalar values. The receipt does
not identify the first rejected input.

### Additional installation probes

Separate setup probes used each entry as a fresh root. Both
[Topics UI](../../patterns-row/apps/topics/ui.tsx) and
[Shared Note](../../patterns-row/apps/shared-note/main.tsx) committed the save
and instantiation. On navigation Chrome displayed
`Pattern subscription refused`. The server reported the following for these two
roots, respectively.

```text
Execution refused phase=projection step=read_view plan=unknown view=2483045620 error=InvalidInput
Execution refused phase=projection step=read_view plan=unknown view=3466226624 error=InvalidInput
```

The view IDs are specific to the generated locks. The diagnostic localizes the
refusal to projection without identifying which input was invalid. A Home
protocols root with an explicit owner binding gave the same refusal. These are
installation probes only. They neither seeded legacy topic child pieces nor
imported the note's Markdown and are excluded from file counts.

## Running the suites

From the checkout root with Deno 2.9.8 and macOS Google Chrome, use
`CF_INTEGRATION_ENGINE=row` to select the
[setup adapter](../../runtime/integration/row-harness.ts). Without the selector,
the existing API, frontend, identity and controller setup remains in use.
`CF_ROW_TARGET` points to the directory containing `debug/cf-row` and
`row-assets`, defaulting to this checkout's `runtime/core/target`. No Rust build
or bundling runs.

The setup shares a deployment among the browsers in a suite. It waits for the
child's listening announcement, CLI receipts, the file input and the mounted
view. Each legacy identity identifies a fresh row principal for the suite. Their
DIDs differ. The harness signs in through the shipped dialog with CDP file
selection. The launcher supplied `--use-mock-keychain` and
`--password-store=basic`. The last browser's teardown signals the owned child by
PID, waits for exit, and removes temporary keys, journals, locks and data.

The default is `127.0.0.1:8270`. Use a distinct `CF_ROW_TEST_PORT` per
concurrent test process. With row mode selected, setting
`CF_ROW_SERVER=ws://127.0.0.1:8276` attaches to an existing disposable
deployment that permits fresh creators. The suite leaves that process and its
data in place. This mode also passed the setup test and the external process was
still running when the test exited.

The supplied prebuilt binary changed during investigation. The reported batch
and setup reruns use a temporary snapshot. Reproduce the snapshot with these
commands and compare both SHA-256 values.

```sh
t=$(mktemp -d -t wave70a)
target=/Users/berni/labs-worktrees/compiled-row-v2/runtime/core/target
mkdir -p "$t/target/debug"
cp "$target/debug/cf-row" "$t/target/debug/"
cp -R "$target/row-assets" "$t/target/"
shasum -a 256 "$t/target/debug/cf-row" "$t/target/row-assets/build-manifest.json"
```

| Artifact            | SHA-256                                                            |
| ------------------- | ------------------------------------------------------------------ |
| cf-row              | `b44336fb2c74eb1984b27575a9bcb37088c6bf6edddc2e9c74791fa38463413a` |
| build-manifest.json | `569b805a34f5f11ad320271abaccffab0244df47af4b56e3fad999a2c5f3a2f0` |

### Pattern file batch

The existing wait helper's diagnostic failure bound was set to 10 seconds. No
elapsed interval signals readiness. The command runs full files with no test
filter.

```sh
CF_ROW_TEST_PORT=8274 CF_INTEGRATION_ENGINE=row CF_ROW_TARGET="$t/target" CF_WAIT_FOR_CONDITION_TIMEOUT_MS=10000 deno test -A --no-check --shuffle=70 patterns/integration/{home-private-inbox,home-profile,home-profile-reload-durability,home-rehydration-churn,fabrichat-deleted-room,fabrichat-join,fabrichat-refused-room,fabrichat,lunch-poll-vote}.test.ts
```

The runner summary was

```text
FAILED | 0 passed | 9 failed (16 steps) (3m39s)

error: Test failed
```

### Setup verification outside the inventory

The [harness test](../../runtime/integration/test/row-harness.test.ts) checks a
committed Topics instance ID after a writer grant. Its browser case signs in two
Homes, clicks Profile and switches the first browser to the second identity. The
first command used the batch diagnostic settings. The second ran with the normal
wait settings.

```sh
CF_ROW_TEST_PORT=8272 CF_INTEGRATION_ENGINE=row CF_ROW_TARGET="$t/target" CF_WAIT_FOR_CONDITION_TIMEOUT_MS=10000 deno test -A --no-check --shuffle=70 runtime/integration/test/row-harness.test.ts
```

```text
running 1 test from ./runtime/integration/test/row-harness.test.ts
row integration setup ...
------- output -------
Row server 127.0.0.1:8272 (PID 81265)
----- output end -----
  installs a Topics root in a space with a second writer ... ok (2s)
  opens separate Homes, clicks Profile and switches the first browser to the second identity ...
------- output -------
Row shell mounted cf://127.0.0.1:8272/did:peer:3zQmcdjQ4CrqDHMxbaYhcZbyCFUTpooHd1AxDHeSVEpZaGYe/~root as did:peer:3zQmcdjQ4CrqDHMxbaYhcZbyCFUTpooHd1AxDHeSVEpZaGYe: "homespace\nMy home\nSpaces\nFavorites\nProfile\nSelf\nAgent runs\nChats\nSocial spaces\nMy Spaces\n\nNo spaces yet. Create one below.\n\nCreate Space\n\nPress Enter to add a l"
Row shell mounted cf://127.0.0.1:8272/did:peer:3zQmd29TuPCwKpMxYFEU9ZdFyUYSiZLuD6eMTputioL7y21x/~root as did:peer:3zQmd29TuPCwKpMxYFEU9ZdFyUYSiZLuD6eMTputioL7y21x: "homespace\nMy home\nSpaces\nFavorites\nProfile\nSelf\nAgent runs\nChats\nSocial spaces\nMy Spaces\n\nNo spaces yet. Create one below.\n\nCreate Space\n\nPress Enter to add a l"
Row shell mounted cf://127.0.0.1:8272/did:peer:3zQmd29TuPCwKpMxYFEU9ZdFyUYSiZLuD6eMTputioL7y21x/~root as did:peer:3zQmd29TuPCwKpMxYFEU9ZdFyUYSiZLuD6eMTputioL7y21x: "homespace\nMy home\nSpaces\nFavorites\nProfile\nSelf\nAgent runs\nChats\nSocial spaces\nMy Spaces\n\nNo spaces yet. Create one below.\n\nCreate Space\n\nPress Enter to add a l"
----- output end -----
  opens separate Homes, clicks Profile and switches the first browser to the second identity ... ok (5s)
row integration setup ... ok (10s)

ok | 1 passed (2 steps) | 0 failed (10s)
```

```sh
CF_INTEGRATION_ENGINE=row CF_ROW_TARGET="$t/target" deno test -A --no-check --shuffle=70 runtime/integration/test/row-harness.test.ts
```

```text
running 1 test from ./runtime/integration/test/row-harness.test.ts
row integration setup ...
------- output -------
Row server 127.0.0.1:8270 (PID 84132)
----- output end -----
  installs a Topics root in a space with a second writer ... ok (1s)
  opens separate Homes, clicks Profile and switches the first browser to the second identity ...
------- output -------
Row shell mounted cf://127.0.0.1:8270/did:peer:3zQmaoFPVDo1fLubG8eu2zqYWFaN6qw59oPW7hCSTxc6Xs4J/~root as did:peer:3zQmaoFPVDo1fLubG8eu2zqYWFaN6qw59oPW7hCSTxc6Xs4J: "homespace\nMy home\nSpaces\nFavorites\nProfile\nSelf\nAgent runs\nChats\nSocial spaces\nMy Spaces\n\nNo spaces yet. Create one below.\n\nCreate Space\n\nPress Enter to add a l"
Row shell mounted cf://127.0.0.1:8270/did:peer:3zQmeum6dNURLJaMEHMdjFgdiTXsm5JoVMT4QHJoyZGnTWYW/~root as did:peer:3zQmeum6dNURLJaMEHMdjFgdiTXsm5JoVMT4QHJoyZGnTWYW: "homespace\nMy home\nSpaces\nFavorites\nProfile\nSelf\nAgent runs\nChats\nSocial spaces\nMy Spaces\n\nNo spaces yet. Create one below.\n\nCreate Space\n\nPress Enter to add a l"
Row shell mounted cf://127.0.0.1:8270/did:peer:3zQmeum6dNURLJaMEHMdjFgdiTXsm5JoVMT4QHJoyZGnTWYW/~root as did:peer:3zQmeum6dNURLJaMEHMdjFgdiTXsm5JoVMT4QHJoyZGnTWYW: "homespace\nMy home\nSpaces\nFavorites\nProfile\nSelf\nAgent runs\nChats\nSocial spaces\nMy Spaces\n\nNo spaces yet. Create one below.\n\nCreate Space\n\nPress Enter to add a l"
----- output end -----
  opens separate Homes, clicks Profile and switches the first browser to the second identity ... ok (7s)
row integration setup ... ok (11s)

ok | 1 passed (2 steps) | 0 failed (11s)
```

With the selector unset, `cd runtime/integration && deno task test` reported
`67 passed (173 steps) | 0 failed | 1 ignored`. The opt-in suite was ignored.
This covers the integration package. The full legacy pattern suite remains
unverified.

## File inventory

The driver column distinguishes the 52 files constructing `ShellIntegration`
(Shell), four launching a browser directly (Browser), 54 using the legacy
multi-runtime harness (Multi), and 36 remaining runner, fixture and support
tests (Other). Multi tests depend on runner sessions, worker IPC or cell
operations that changing browser setup cannot replace. The pattern column
identifies what each test exercises. A matching name alone does not establish
equivalent behavior.

| File                                                                                                               | Pattern or subject                  | Driver  | Result                           | First finding or reason not run                                                                       |
| ------------------------------------------------------------------------------------------------------------------ | ----------------------------------- | ------- | -------------------------------- | ----------------------------------------------------------------------------------------------------- |
| [agent-book-inputs.test.ts](./agent-book-inputs.test.ts)                                                           | Book recommendations                | Other   | `not-run`                        | Agent queue fixture passes book cells by handle.                                                      |
| [agent-book-recommendations.test.ts](./agent-book-recommendations.test.ts)                                         | Book recommendations                | Other   | `not-run`                        | Legacy pattern test and agent runner.                                                                 |
| [all.test.ts](./all.test.ts)                                                                                       | Self-named pattern entries          | Other   | `not-run`                        | Walks the legacy source tree and compiles with PiecesController.                                      |
| [cell-flip-shaping.test.ts](./cell-flip-shaping.test.ts)                                                           | Shape input echo                    | Other   | `not-run`                        | Instrumented renderer writes and scheduler wake counts.                                               |
| [cellset-lww-lost-update.test.ts](./cellset-lww-lost-update.test.ts)                                               | LWW list                            | Multi   | `not-run`                        | Blind remove and concurrent push on the same cell.                                                    |
| [cellset-lww.test.ts](./cellset-lww.test.ts)                                                                       | Drafted chat                        | Multi   | `not-run`                        | Concurrent writes to a bound scalar cell.                                                             |
| [cf-checkbox.test.ts](./cf-checkbox.test.ts)                                                                       | Checkbox cell and disabled fixture  | Shell   | `not-run`                        | No rebuilt entry. Exercises bound checkbox and disabled states.                                       |
| [cf-code-editor-collaboration.test.ts](./cf-code-editor-collaboration.test.ts)                                     | Collaborative code editor           | Shell   | `not-run`                        | No port of the two-browser editor fixture or cell observer.                                           |
| [cf-code-editor.test.ts](./cf-code-editor.test.ts)                                                                 | Code editor cell                    | Shell   | `not-run`                        | No port of the cursor and cell synchronization fixture.                                               |
| [cf-iframe-bridge-multi-user.test.ts](./cf-iframe-bridge-multi-user.test.ts)                                       | Iframe bridge                       | Shell   | `not-run`                        | Guest bridge and per-user host cells.                                                                 |
| [cf-render-handler-child.test.ts](./cf-render-handler-child.test.ts)                                               | Handler child render                | Shell   | `not-run`                        | Child computation and mount under cf-render.                                                          |
| [cf-render.test.ts](./cf-render.test.ts)                                                                           | Nested counter and subpath          | Shell   | `not-run`                        | No corresponding cf-render fixtures.                                                                  |
| [cfc-authorized-save.test.ts](./cfc-authorized-save.test.ts)                                                       | Authorized save                     | Shell   | `not-run`                        | Legacy trusted surface and lookalike host control.                                                    |
| [cfc-authorship-chat.test.ts](./cfc-authorship-chat.test.ts)                                                       | Authorship chat                     | Shell   | `not-run`                        | Legacy avatar and author-label checks.                                                                |
| [cfc-browser-helpers.test.ts](./cfc-browser-helpers.test.ts)                                                       | Browser helpers                     | Browser | `not-run`                        | Synthetic controls and probe tests without a deployment.                                              |
| [cfc-custody-projector.test.ts](./cfc-custody-projector.test.ts)                                                   | Custody answer room                 | Other   | `not-run`                        | Memory v2 custody, projector and publication rules.                                                   |
| [cfc-group-chat-demo-multi-runtime.test.ts](./cfc-group-chat-demo-multi-runtime.test.ts)                           | CFC group chat                      | Multi   | `not-run`                        | PerSpace messages across runner sessions.                                                             |
| [cfc-group-chat-demo-two-browsers.test.ts](./cfc-group-chat-demo-two-browsers.test.ts)                             | CFC group chat                      | Shell   | `not-run`                        | Legacy profile isolation and v2 storage observations.                                                 |
| [cfc-group-chat-demo.test.ts](./cfc-group-chat-demo.test.ts)                                                       | CFC group chat                      | Shell   | `not-run`                        | No port of the demo and its trusted send surface.                                                     |
| [cfc-prepare.test.ts](./cfc-prepare.test.ts)                                                                       | CFC prepare                         | Shell   | `not-run`                        | Legacy bubble size ladder and worker profiler.                                                        |
| [cfc-render-policy-demo.test.ts](./cfc-render-policy-demo.test.ts)                                                 | CFC render policy                   | Shell   | `not-run`                        | Legacy display ceiling and trusted reveal.                                                            |
| [cfc-spec-gallery.test.ts](./cfc-spec-gallery.test.ts)                                                             | CFC gallery                         | Shell   | `not-run`                        | No port of the forward, command and safe-link gallery.                                                |
| [cfc-staged-publish.test.ts](./cfc-staged-publish.test.ts)                                                         | CFC staged publish                  | Shell   | `not-run`                        | No port of the trusted save, review and publish fixture.                                              |
| [chat-note.test.ts](./chat-note.test.ts)                                                                           | Chat Note                           | Shell   | `not-run`                        | Separate LLM chat fixture without a row entry.                                                        |
| [chatbot.test.ts](./chatbot.test.ts)                                                                               | Chatbot                             | Shell   | `not-run`                        | Legacy system chatbot and LLM configuration.                                                          |
| [collection-naming-concurrency.test.ts](./collection-naming-concurrency.test.ts)                                   | Collection naming                   | Other   | `not-run`                        | Concurrent legacy named member creation.                                                              |
| [collection-naming-member-name.test.ts](./collection-naming-member-name.test.ts)                                   | Collection naming board             | Other   | `not-run`                        | Reads stored member names in another runner session.                                                  |
| [convergence-storm.test.ts](./convergence-storm.test.ts)                                                           | Convergence chat and storm fixtures | Multi   | `not-run`                        | Runner session fan-out and observer convergence.                                                      |
| [counter.test.ts](./counter.test.ts)                                                                               | Counter                             | Shell   | `not-run`                        | No row counter. Direct result writes and result-cell sink also required.                              |
| [data-file-multi-runtime.test.ts](./data-file-multi-runtime.test.ts)                                               | Data file                           | Multi   | `not-run`                        | Legacy program bundle and attached file access.                                                       |
| [default-app.test.ts](./default-app.test.ts)                                                                       | Default app and Notebook            | Shell   | `not-run`                        | No rebuilt default app or Notebook. Uses pattern source routes and optional worker profiling.         |
| [delay-proxy.test.ts](./delay-proxy.test.ts)                                                                       | Delay proxy and space access        | Multi   | `not-run`                        | Transport timing control for runner workers.                                                          |
| [drafted-chat-chained-event-gate-multi-runtime.test.ts](./drafted-chat-chained-event-gate-multi-runtime.test.ts)   | Drafted chat                        | Multi   | `not-run`                        | Memory v2 sender event ordering.                                                                      |
| [drafted-chat-scopes-multi-runtime.test.ts](./drafted-chat-scopes-multi-runtime.test.ts)                           | Drafted chat                        | Multi   | `not-run`                        | Draft isolation across legacy scopes.                                                                 |
| [drag-drop-demo.test.ts](./drag-drop-demo.test.ts)                                                                 | Drag and drop                       | Shell   | `not-run`                        | No port of the dragged item cell fixture.                                                             |
| [drag-reorder-list.test.ts](./drag-reorder-list.test.ts)                                                           | Drag reorder list                   | Shell   | `not-run`                        | No port of the reordered drag source fixture.                                                         |
| [fabrichat-add-offer-multi-runtime.test.ts](./fabrichat-add-offer-multi-runtime.test.ts)                           | FabriChat offers                    | Multi   | `not-run`                        | Room addition by address and offer delivery.                                                          |
| [fabrichat-composer-drafts.test.ts](./fabrichat-composer-drafts.test.ts)                                           | FabriChat room                      | Shell   | `not-run`                        | Requires stream sidecar, result sinks and thread entity IDs.                                          |
| [fabrichat-container-index.test.ts](./fabrichat-container-index.test.ts)                                           | FabriChat container                 | Other   | `not-run`                        | Manager and room cells track declared conversations.                                                  |
| [fabrichat-created-room-multi-runtime.test.ts](./fabrichat-created-room-multi-runtime.test.ts)                     | FabriChat room creation             | Multi   | `not-run`                        | Manager creates a child room under server execution.                                                  |
| [fabrichat-deleted-room.test.ts](./fabrichat-deleted-room.test.ts)                                                 | Home → FabriChat                    | Shell   | `needs-step-or-assertion-change` | Profile tab mismatch at L75 (1 case).                                                                 |
| [fabrichat-file-store-multi-runtime.test.ts](./fabrichat-file-store-multi-runtime.test.ts)                         | FabriChat file store                | Multi   | `not-run`                        | Room follows a linked store.                                                                          |
| [fabrichat-flat-manager-send.test.ts](./fabrichat-flat-manager-send.test.ts)                                       | FabriChat manager                   | Other   | `not-run`                        | Legacy flat and labeled manager writes.                                                               |
| [fabrichat-held-tab-release.test.ts](./fabrichat-held-tab-release.test.ts)                                         | FabriChat room                      | Shell   | `not-run`                        | Memory v2 release and held-tab resumption.                                                            |
| [fabrichat-join.test.ts](./fabrichat-join.test.ts)                                                                 | Home → FabriChat                    | Shell   | `needs-step-or-assertion-change` | Profile tab mismatch at L438 (4 cases).                                                               |
| [fabrichat-labeled-catalog-multi-runtime.test.ts](./fabrichat-labeled-catalog-multi-runtime.test.ts)               | FabriChat catalog                   | Multi   | `not-run`                        | Labeled catalog and room offers.                                                                      |
| [fabrichat-labeled-inbox-multi-runtime.test.ts](./fabrichat-labeled-inbox-multi-runtime.test.ts)                   | FabriChat inbox                     | Multi   | `not-run`                        | Labeled pointer to private inbox.                                                                     |
| [fabrichat-labeled-manager-multi-runtime.test.ts](./fabrichat-labeled-manager-multi-runtime.test.ts)               | FabriChat manager                   | Multi   | `not-run`                        | Labeled manager sends and member additions.                                                           |
| [fabrichat-labeled-own-profile-multi-runtime.test.ts](./fabrichat-labeled-own-profile-multi-runtime.test.ts)       | FabriChat profile                   | Multi   | `not-run`                        | Group creation with a labeled profile.                                                                |
| [fabrichat-manager-profile-wish-multi-runtime.test.ts](./fabrichat-manager-profile-wish-multi-runtime.test.ts)     | FabriChat manager                   | Multi   | `not-run`                        | Profile wish and memory v2.                                                                           |
| [fabrichat-manager-quiet-multi-runtime.test.ts](./fabrichat-manager-quiet-multi-runtime.test.ts)                   | FabriChat manager                   | Multi   | `not-run`                        | Counts v2 commits after synchronization.                                                              |
| [fabrichat-manager-sessions-multi-runtime.test.ts](./fabrichat-manager-sessions-multi-runtime.test.ts)             | FabriChat manager                   | Multi   | `not-run`                        | Counts session-scoped documents.                                                                      |
| [fabrichat-manager.test.ts](./fabrichat-manager.test.ts)                                                           | FabriChat manager                   | Other   | `not-run`                        | Legacy manager schemas and room creation fixtures.                                                    |
| [fabrichat-offer-no-stream-multi-runtime.test.ts](./fabrichat-offer-no-stream-multi-runtime.test.ts)               | FabriChat offers                    | Multi   | `not-run`                        | Inbox lacking the offer stream.                                                                       |
| [fabrichat-placed-room.test.ts](./fabrichat-placed-room.test.ts)                                                   | FabriChat placement                 | Other   | `not-run`                        | Legacy placement, room and private catalog fixtures.                                                  |
| [fabrichat-placement-deleted.test.ts](./fabrichat-placement-deleted.test.ts)                                       | FabriChat placement                 | Other   | `not-run`                        | Memory v2 deleted-space state.                                                                        |
| [fabrichat-refused-room.test.ts](./fabrichat-refused-room.test.ts)                                                 | Home → FabriChat                    | Shell   | `needs-step-or-assertion-change` | Profile tab mismatch at L74 (1 case).                                                                 |
| [fabrichat-repeated-creates-multi-runtime.test.ts](./fabrichat-repeated-creates-multi-runtime.test.ts)             | FabriChat manager                   | Multi   | `not-run`                        | Repeated group creation through manager streams.                                                      |
| [fabrichat-room-fixture.test.ts](./fabrichat-room-fixture.test.ts)                                                 | FabriChat fixture                   | Other   | `not-run`                        | Unit checks for message headings, authors and thread roots.                                           |
| [fabrichat-room-list-adoption.test.ts](./fabrichat-room-list-adoption.test.ts)                                     | FabriChat room list                 | Multi   | `not-run`                        | Adoption from catalog rather than membership.                                                         |
| [fabrichat-room-list-derived.test.ts](./fabrichat-room-list-derived.test.ts)                                       | FabriChat room list                 | Multi   | `not-run`                        | Derived manager list across sessions.                                                                 |
| [fabrichat-room-list-kept-rooms.test.ts](./fabrichat-room-list-kept-rooms.test.ts)                                 | FabriChat room list                 | Multi   | `not-run`                        | Memory v2 retained room state.                                                                        |
| [fabrichat-room-list-offered.test.ts](./fabrichat-room-list-offered.test.ts)                                       | FabriChat room list                 | Multi   | `not-run`                        | Adoption via an offer and roster.                                                                     |
| [fabrichat-room-members-multi-runtime.test.ts](./fabrichat-room-members-multi-runtime.test.ts)                     | FabriChat members                   | Multi   | `not-run`                        | Profile and roster visibility across sessions.                                                        |
| [fabrichat-room-profile-wish-multi-runtime.test.ts](./fabrichat-room-profile-wish-multi-runtime.test.ts)           | FabriChat room                      | Multi   | `not-run`                        | Room profile wish resolution.                                                                         |
| [fabrichat-room-sessions-multi-runtime.test.ts](./fabrichat-room-sessions-multi-runtime.test.ts)                   | FabriChat room                      | Multi   | `not-run`                        | Room state in session-scoped documents.                                                               |
| [fabrichat-rooms-unservable-entry-multi-runtime.test.ts](./fabrichat-rooms-unservable-entry-multi-runtime.test.ts) | FabriChat catalog                   | Multi   | `not-run`                        | Manager handling of an unservable catalog entry.                                                      |
| [fabrichat-row-first-act.test.ts](./fabrichat-row-first-act.test.ts)                                               | FabriChat room                      | Shell   | `not-run`                        | First reaction and reply use seeded legacy room rows and v2 state.                                    |
| [fabrichat-spaces-multi-runtime.test.ts](./fabrichat-spaces-multi-runtime.test.ts)                                 | FabriChat spaces                    | Multi   | `not-run`                        | Room access by member and stranger.                                                                   |
| [fabrichat-stamped-catalog-multi-runtime.test.ts](./fabrichat-stamped-catalog-multi-runtime.test.ts)               | FabriChat catalog                   | Multi   | `not-run`                        | Stamped catalog entries on group creation.                                                            |
| [fabrichat-stamped-records-multi-runtime.test.ts](./fabrichat-stamped-records-multi-runtime.test.ts)               | FabriChat records                   | Multi   | `not-run`                        | Stamped group and notification records.                                                               |
| [fabrichat-stamped-title-offers-multi-runtime.test.ts](./fabrichat-stamped-title-offers-multi-runtime.test.ts)     | FabriChat offers                    | Multi   | `not-run`                        | Stamped title in a group offer.                                                                       |
| [fabrichat-update-rehearsal.test.ts](./fabrichat-update-rehearsal.test.ts)                                         | Home and FabriChat                  | Other   | `not-run`                        | Rehearses legacy source updates against stored v2 data.                                               |
| [fabrichat.test.ts](./fabrichat.test.ts)                                                                           | FabriChat room                      | Shell   | `fails`                          | Root instantiate rejected as invalid. Unbound inputs include thread, quote, picked, editing, pending. |
| [fabrifile-store-profile-wish-multi-runtime.test.ts](./fabrifile-store-profile-wish-multi-runtime.test.ts)         | FabriFile store                     | Multi   | `not-run`                        | Profile wish in a linked file store.                                                                  |
| [fabrifile-store.test.ts](./fabrifile-store.test.ts)                                                               | FabriFile store                     | Other   | `not-run`                        | Legacy store operations. No standalone row entry.                                                     |
| [fetch-json.test.ts](./fetch-json.test.ts)                                                                         | Fetch JSON                          | Shell   | `not-run`                        | No port of the HTTP example.                                                                          |
| [home-interface-schemas.test.ts](./home-interface-schemas.test.ts)                                                 | Home                                | Other   | `not-run`                        | Loopback storage and authored schema projections.                                                     |
| [home-interface-upgrade.test.ts](./home-interface-upgrade.test.ts)                                                 | Home                                | Other   | `not-run`                        | Emulated storage, historical source and in-place pattern upgrades.                                    |
| [home-private-inbox.test.ts](./home-private-inbox.test.ts)                                                         | Home                                | Shell   | `needs-step-or-assertion-change` | Profile tab mismatch at L64 (1 case).                                                                 |
| [home-profile-reload-durability.test.ts](./home-profile-reload-durability.test.ts)                                 | Home                                | Shell   | `needs-step-or-assertion-change` | Profile tab mismatch at L99 (2 cases).                                                                |
| [home-profile.test.ts](./home-profile.test.ts)                                                                     | Home                                | Shell   | `needs-step-or-assertion-change` | Profile tab mismatch at L190 and other Profile clicks (5 cases).                                      |
| [home-rehydration-churn.test.ts](./home-rehydration-churn.test.ts)                                                 | Home                                | Shell   | `needs-step-or-assertion-change` | Profile tab mismatch at L117 (2 cases).                                                               |
| [home-shared-space-catalog.test.ts](./home-shared-space-catalog.test.ts)                                           | Home catalog                        | Other   | `not-run`                        | Catalog revisions, retitle handlers and memory v2.                                                    |
| [iframe-donut-menu.test.ts](./iframe-donut-menu.test.ts)                                                           | Donut menu                          | Shell   | `not-run`                        | Iframe guest driver and legacy guest UI.                                                              |
| [iframe-firebreak-commons.test.ts](./iframe-firebreak-commons.test.ts)                                             | Firebreak Commons                   | Shell   | `not-run`                        | Iframe guest actions and local selection.                                                             |
| [iframe-verb-list.test.ts](./iframe-verb-list.test.ts)                                                             | Verb list                           | Shell   | `not-run`                        | Iframe guest-to-host verb bridge.                                                                     |
| [instantiate-pattern.test.ts](./instantiate-pattern.test.ts)                                                       | Instantiate pattern                 | Shell   | `not-run`                        | No example or destination counter port.                                                               |
| [list-scoped-element-multi-runtime.test.ts](./list-scoped-element-multi-runtime.test.ts)                           | List scoped element                 | Multi   | `not-run`                        | Instantiates cells in each scope.                                                                     |
| [llm.test.ts](./llm.test.ts)                                                                                       | LLM example                         | Shell   | `not-run`                        | No rebuilt example. Uses configured model access.                                                     |
| [loom-chat-room-multi-runtime.test.ts](./loom-chat-room-multi-runtime.test.ts)                                     | Loom chat room                      | Multi   | `not-run`                        | Concurrent room creation and binding.                                                                 |
| [loom-meeting-multi-runtime.test.ts](./loom-meeting-multi-runtime.test.ts)                                         | Loom meeting                        | Multi   | `not-run`                        | Portable identity on a legacy binding.                                                                |
| [loom-overlay-multi-runtime.test.ts](./loom-overlay-multi-runtime.test.ts)                                         | Loom overlay                        | Multi   | `not-run`                        | Durable per-user hide across sessions.                                                                |
| [lunch-poll-diagnose.test.ts](./lunch-poll-diagnose.test.ts)                                                       | Lunch Poll diagnostics              | Other   | `not-run`                        | Legacy benchmark arguments, runtime case and cell links.                                              |
| [lunch-poll-keyed-votes.test.ts](./lunch-poll-keyed-votes.test.ts)                                                 | Lunch Poll                          | Multi   | `not-run`                        | Reads keyed vote entities across runner sessions.                                                     |
| [lunch-poll-vote.test.ts](./lunch-poll-vote.test.ts)                                                               | Lunch Poll                          | Shell   | `fails`                          | Root instantiate rejected as invalid. Unbound inputs include profile, host, editing.                  |
| [multi-runtime-fidelity.test.ts](./multi-runtime-fidelity.test.ts)                                                 | Fabric value echo                   | Multi   | `not-run`                        | Command transport and legacy Fabric values.                                                           |
| [multi-runtime-harness-pattern-environment.test.ts](./multi-runtime-harness-pattern-environment.test.ts)           | Share intake                        | Multi   | `not-run`                        | Runner pattern environment ownership.                                                                 |
| [multi-runtime-harness.test.ts](./multi-runtime-harness.test.ts)                                                   | Space access fixture                | Multi   | `not-run`                        | Session and worker lifecycle of the harness itself.                                                   |
| [nested-counter.test.ts](./nested-counter.test.ts)                                                                 | Nested counter                      | Shell   | `not-run`                        | No row entry for nested counter and direct cell operations.                                           |
| [note-append-link.test.ts](./note-append-link.test.ts)                                                             | Note                                | Other   | `not-run`                        | Legacy note appendLink and document ID. Shared Note is a separate pattern.                            |
| [owner-private-inbox-multi-runtime.test.ts](./owner-private-inbox-multi-runtime.test.ts)                           | Owner private inbox                 | Multi   | `not-run`                        | Delivery from sender handlers.                                                                        |
| [parking-coordinator-admin-view.test.ts](./parking-coordinator-admin-view.test.ts)                                 | Parking coordinator                 | Shell   | `not-run`                        | No row entry for this factory example.                                                                |
| [private-inbox-labeled-pointer-multi-runtime.test.ts](./private-inbox-labeled-pointer-multi-runtime.test.ts)       | Private inbox                       | Multi   | `not-run`                        | Labeled inbox pointer replacement.                                                                    |
| [private-inbox-multi-runtime.test.ts](./private-inbox-multi-runtime.test.ts)                                       | Private inbox                       | Multi   | `not-run`                        | Inbox child space and legacy access list.                                                             |
| [profile-before-home.test.ts](./profile-before-home.test.ts)                                                       | Profile create surface              | Shell   | `not-run`                        | Requires the wish fixture before Home exists.                                                         |
| [profile-create-surface-multi-runtime.test.ts](./profile-create-surface-multi-runtime.test.ts)                     | Profile create surface              | Multi   | `not-run`                        | Legacy system profile pattern and session.                                                            |
| [profile-embed.test.ts](./profile-embed.test.ts)                                                                   | Profile embed                       | Shell   | `not-run`                        | No equivalent exported profile streams.                                                               |
| [profile-suggestion-multi-runtime.test.ts](./profile-suggestion-multi-runtime.test.ts)                             | Profile suggestion                  | Multi   | `not-run`                        | Legacy profile creation and wish resolution.                                                          |
| [reactive-vote-rows-browser.test.ts](./reactive-vote-rows-browser.test.ts)                                         | Reactive vote rows                  | Browser | `not-run`                        | Custom browser login, cell probes and replica controls.                                               |
| [reactive-vote-rows-reconnect.test.ts](./reactive-vote-rows-reconnect.test.ts)                                     | Reactive vote rows                  | Multi   | `not-run`                        | Reconnect and replica catch-up fixtures.                                                              |
| [reactive-vote-rows.test.ts](./reactive-vote-rows.test.ts)                                                         | Reactive vote rows                  | Multi   | `not-run`                        | Memory v2 replica and nested row filter.                                                              |
| [recommend-a-book-agent.test.ts](./recommend-a-book-agent.test.ts)                                                 | Recommend a Book                    | Multi   | `not-run`                        | Visitor agent fixture.                                                                                |
| [recommend-a-book-privacy.test.ts](./recommend-a-book-privacy.test.ts)                                             | Recommend a Book                    | Multi   | `not-run`                        | Visitor library and reviewed book submission.                                                         |
| [recommend-a-book.test.ts](./recommend-a-book.test.ts)                                                             | Recommend a Book                    | Other   | `not-run`                        | Legacy library seeding and invitation publication.                                                    |
| [share-intake-multi-runtime.test.ts](./share-intake-multi-runtime.test.ts)                                         | Share intake                        | Multi   | `not-run`                        | Space registration and cross-space offers.                                                            |
| [share-space-reclassify-two-browsers.test.ts](./share-space-reclassify-two-browsers.test.ts)                       | Share owner and live fixtures       | Shell   | `not-run`                        | Legacy source and reader reclassification over memory v2.                                             |
| [shared-note.test.ts](./shared-note.test.ts)                                                                       | Shared Note                         | Shell   | `not-run`                        | Needs an imported Markdown fixture and a live result-cell observer. See projection probe.             |
| [shared-profile.test.ts](./shared-profile.test.ts)                                                                 | Shared profile demo                 | Shell   | `not-run`                        | Legacy per-user Home profile wish. No demo port.                                                      |
| [social-space-people-panel.test.ts](./social-space-people-panel.test.ts)                                           | Social space and FabriChat          | Shell   | `not-run`                        | Requires legacy room, ACLManager and profile inbox cells.                                             |
| [space-access-multi-runtime.test.ts](./space-access-multi-runtime.test.ts)                                         | Space access                        | Multi   | `not-run`                        | Legacy room membership and denial of reads.                                                           |
| [space-history.test.ts](./space-history.test.ts)                                                                   | Counter and shell history           | Shell   | `not-run`                        | Counter port absent. Requires legacy sequence numbers and source revisions.                           |
| [sqlite-db-owner-multi-runtime.test.ts](./sqlite-db-owner-multi-runtime.test.ts)                                   | SQLite owner                        | Multi   | `not-run`                        | Handle ownership across clients.                                                                      |
| [sqlite-read-clearance-multi-runtime.test.ts](./sqlite-read-clearance-multi-runtime.test.ts)                       | SQLite clearance                    | Multi   | `not-run`                        | Reader-specific admissible rows.                                                                      |
| [storage-network-gate.test.ts](./storage-network-gate.test.ts)                                                     | Storage network gate                | Other   | `not-run`                        | HTTP forwarding and storage transport control.                                                        |
| [sx2-effect-channel.test.ts](./sx2-effect-channel.test.ts)                                                         | SX2 navigation                      | Other   | `not-run`                        | Memory v2 optimistic effect, acknowledgment and retirement.                                           |
| [sx2-events.test.ts](./sx2-events.test.ts)                                                                         | SX2 counter                         | Other   | `not-run`                        | Memory v2 event submission and coalescing.                                                            |
| [sx2-scale.test.ts](./sx2-scale.test.ts)                                                                           | SX2 counter                         | Other   | `not-run`                        | Memory v2 serving budget under effect fan-out.                                                        |
| [sx2-serving-loop.test.ts](./sx2-serving-loop.test.ts)                                                             | SX2 counter                         | Other   | `not-run`                        | Memory v2 amplification and propagation.                                                              |
| [sx2-speculation.test.ts](./sx2-speculation.test.ts)                                                               | SX2 counter                         | Other   | `not-run`                        | Memory v2 speculation overlay and watermark retirement.                                               |
| [time-capability-full.test.ts](./time-capability-full.test.ts)                                                     | Clock capability                    | Other   | `not-run`                        | Legacy full pattern-set gate.                                                                         |
| [time-capability-intrinsics.test.ts](./time-capability-intrinsics.test.ts)                                         | Clock intrinsics                    | Other   | `not-run`                        | Legacy gated Date and Math in lifts.                                                                  |
| [time-capability.test.ts](./time-capability.test.ts)                                                               | Clock capability                    | Other   | `not-run`                        | Handler, lift and clock wish fixtures.                                                                |
| [topic-author-migration.test.ts](./topic-author-migration.test.ts)                                                 | Topics                              | Other   | `not-run`                        | Legacy topic version and author migration.                                                            |
| [topic-board-child-contract.test.ts](./topic-board-child-contract.test.ts)                                         | Topics board                        | Other   | `not-run`                        | Child topic cells, index rows and inbound edges.                                                      |
| [topic-board-demo.test.ts](./topic-board-demo.test.ts)                                                             | Topics board                        | Shell   | `not-run`                        | Requires seeded child pieces, backlinks and independent comment cell reader.                          |
| [topic-board-fixture.test.ts](./topic-board-fixture.test.ts)                                                       | Topics fixtures                     | Other   | `not-run`                        | Unit checks for generated titles and cross-references.                                                |
| [topic-board-paging.test.ts](./topic-board-paging.test.ts)                                                         | Topics board                        | Shell   | `not-run`                        | Requires seeded child pieces, activity index and legacy session navigation.                           |
| [topic-board-seed.test.ts](./topic-board-seed.test.ts)                                                             | Topics board                        | Other   | `not-run`                        | Legacy seed persistence through PiecesController.                                                     |
| [topic-board-session.test.ts](./topic-board-session.test.ts)                                                       | Topics board                        | Other   | `not-run`                        | BoardSession and runner result subscriptions.                                                         |
| [topic-create-onscreen.test.ts](./topic-create-onscreen.test.ts)                                                   | Topics board                        | Shell   | `not-run`                        | Two board controllers and timed addTopic stream writes.                                               |
| [topic-retraction-controls.test.ts](./topic-retraction-controls.test.ts)                                           | Topics board                        | Shell   | `not-run`                        | Seeds child comments and links through result streams.                                                |
| [topics-browser-measurement.test.ts](./topics-browser-measurement.test.ts)                                         | Topics telemetry                    | Other   | `not-run`                        | Measurement helper tests without a row shell.                                                         |
| [topics-navigation-helpers.test.ts](./topics-navigation-helpers.test.ts)                                           | Topics navigation                   | Browser | `not-run`                        | Synthetic links and cf-navigate events.                                                               |
| [topics-navigation.test.ts](./topics-navigation.test.ts)                                                           | Topics board                        | Shell   | `not-run`                        | Requires two addTopic calls, child FIDs and scheduler log checks.                                     |
| [waitForBoardCards.test.ts](./waitForBoardCards.test.ts)                                                           | Topics paging helper                | Browser | `not-run`                        | Synthetic card pages and view settlement.                                                             |
