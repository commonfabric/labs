# Compiled row browser

Open the URL printed by the [compiled row server](../core/README.md). Lunch Poll
opens by default. The workspace navigation links to FabriChat, Home, and Topics.
Browser storage isolates local sessions, so use a new browser profile to try
another identity.

In the current Lunch Poll, the first participant to join hosts the poll. Joined
participants can use **Claim host** to take over. The host can add options and
update their titles from **Poll host**. Existing votes stay with the option
after a title change. Older polls gain these controls after the
[packaged Lunch Poll upgrade](../core/server/README.md#upgrade-a-retained-lunch-poll).

In Home, create a private room, **Select** it, and follow **Open room**.
**Rename private room** updates the label while keeping the room's address,
selection, and messages. **Create profile** appends a second local profile.
Select its card to edit it, and use **Select original profile** to return. The
signed-in actor owns the saved profiles and rooms. Profile selection controls
the Home editor.

Open **Installed patterns** in the sidebar to find operator-installed patterns.
They also open directly with `?plan=<id>`. The generic view displays the
session's projected rows. Writers can submit actions using the arguments
declared by the installed descriptor. To pass a row identifier to an action,
copy its **Row ID** from the view. **Pattern source** opens the installed
authoring source. Installed views clear on disconnect and reload from the server
when the session reconnects.

An installed pattern can supply a verified authored template. The browser binds
it to the authorized projection and dispatches its declared actions through the
same session as the generated forms. Authored actions can carry the row key
directly from the rendered item.

The Wasm worker installs the exact plan digest named by an authenticated
writer's prediction offer and the active descriptor. A complete snapshot offer
or a verified held-row offer can support a local result. The packaged Lunch Poll
currently supplies complete snapshots. Eligible installed public plans such as
Checklist use already projected rows.

The current view marks its source with `#content[data-view-source]` and
increments `data-wasm-evaluations` only for a prediction it accepts. Scoped
subscriptions send an initial view and ordered deltas. The browser tracks the
authoritative view and discards stale local results. Retry after an interrupted
write sends the original event ID and payload.

The first entry in a startup catalog opens at the workspace root. Each entry can
supply a plain-text description alongside its title. An explicit workload URL
selects that workload, including after reload and Back. The navigation links
keep their own order independently of the launch selection.

## Browser smoke

Start the row server with a new disposable SQLite path and port 17367. From the
repository root, install the pinned browser test dependencies, install Chromium,
and run the smoke.

```sh
npm ci --prefix runtime/row-client/test
runtime/row-client/test/node_modules/.bin/playwright install --only-shell chromium
ROW_SMOKE_PORT=17367 node runtime/row-client/test/smoke.cjs
```

The smoke opens three isolated browser contexts and writes fixture data. It
verifies a predicted vote rolls back on a real receipt conflict and that an
interrupted request can retry a committed vote. It also checks General
conversation and replies, confirms a private room keeps its title and messages
after reload, verifies outsider denial, and files linked topics. It also checks
that remote edits converge via deltas without full view requests and a reconnect
catches up from a fresh snapshot. Set `ROW_SMOKE_ARTIFACTS` to save screenshots
in an external directory. Set `CHROME_PATH` to use an existing Chrome binary.

With the separately compiled Checklist fixture installed on a disposable server,
run `node runtime/row-client/test/installed.cjs http://127.0.0.1:17367/`. It
checks the four built-in routes, finds Checklist through the catalog, and
exercises the add form and the keyed Done button from the compiled template. An
independent reader observes the updates and reloads the persisted result. For a
Checklist artifact without an authored template, add `--generic` to exercise the
generated forms.

The authored Checklist form uses the registered Common Fabric `cf-input` through
a local text draft handle. The event goes through the normal authorized verb
request. An accepted event resets the same mounted input, including when the
committed default is already empty. The form defers submission during IME
composition. An ordinary draft update preserves pending edits and the active
composition. A form reset cancels pending writes and applies the reset when
composition ends. This binding covers a named text argument on an exported form
verb. Display bindings to durable cells, private labels, and other registered
components require additional contracts.

The original component and its Lit dependencies arrive in a separate lazy
bundle. The server build checks that its source graph excludes the full runner,
HTML renderer, and runtime client. The installed-pattern browser test visits the
four default demo screens before asserting that opening Checklist fetches the
optional component. If either lazy module fails to load, the form blocks
submission and asks the user to reopen the view. A later mount retries the load.
Field validation continues to report errors in entered values.

## Row-owned child

`Owned items` and `Personal queue` import the same
[Item child module](../../row-patterns/samples/owned-item.child.tsx). It
declares its own handler and renders a button over the kept row's binding. Each
parent binds the handler to its own relation and chooses the exported verb name.
The server verifies one issuer-scoped put and any scalar reads of the same row.
The browser sends a signed actor-, site-, and row-bound capability. The store
checks the current issuer and injects the owner argument within the transaction.

With a disposable server started with `--operator-dir /path/to/operator`,
compile and install both samples from the repository root.

```sh
for sample in owned-items personal-queue; do
  deno run --frozen --allow-read --allow-env base/pattern-compiler/src/cli.ts \
    --artifact "row-patterns/samples/$sample.tsx" \
    "row-patterns/samples/$sample.lock.json" "$sample" |
    curl -fsS --unix-socket /path/to/operator/install.sock \
      -H 'Content-Type: application/json' --data-binary @- \
      "http://localhost/spaces/default/install/$sample"
done
node runtime/row-client/test/owned-items.cjs http://127.0.0.1:17367/ --reuse
```

The smoke checks keyed DOM identity across reorder, same-owner neighbor
substitution, unbound dispatch, cross-actor and cross-parent refusal, and one
accepted child change in each parent. This slice uses an identity-preserving
projection of an issuer-owned source relation. The source viewer displays the
exact parent and imported child texts from the installed compiler artifact.

The [sparse card](../../row-patterns/samples/occurrence-card.child.tsx) adds
literal defaults over a separate issuer-scoped state relation. Reading an
unwritten card uses its defaults and stores nothing. State follows the owning
row across sorted and filtered views, and removing that row also retires the
child state. Writes use the current owner and filter at admission.

A local operator can link that child from a separately compiled and installed
provider. Pass the provider's compiled artifact with `--child-artifact`, its
installed name with `--child-provider`, and the component site with
`--child-site` to `runtime/core/server/install-pattern.py`. The consumer
contains a pinned code reference until installation. The host matches the
provider plan and component digests and compares binding fields by their locked
IDs. It stores the resolved program, then the native verifier checks its owner
authority. Each consumer keeps its own scoped state.

The [composition acceptance](../core/tests/composition/child_occurrences.py)
exercises defaults, scope and field checks, browser reorder and filtering,
restart, and owner deletion.

The [shared card](../../row-patterns/samples/shared-occurrences.tsx) binds a
public row to a separate sparse state row for each viewer. Its handler can read
the public title at the current bound key and store it in that viewer's state.
Only the parent issuer manages the shared row. Each writer receives a scoped
child handle, and readers receive the public card with defaults. A new viewer
write changes that viewer's view position. Removing the shared row retires its
child state for every viewer.

The
[shared occurrence acceptance](../core/tests/composition/shared_occurrences.py)
checks the bound input, two writer sessions, reader defaults, live subscription
isolation, and replay after restart. Nested and dynamically installed child
instances, independent query and reference inputs, and D6 reference writes
remain open.

## Tab-local views of shared records

The compiled Tab Board splits a shared record collection and each tab's local
choice into separate plans. Open the board in two tabs under one login, file a
North and a South record, and select a different group in each tab. Reader
sessions can change their local filter. The source page links to both compiled
stages. On a fresh tab the authenticated first frame includes the default group
and its matching records. Later edits and changes to shared records run the
compiled tab stage in the Wasm worker. Reloading clears the local choice. A
worker keeps the verified plan and the latest public inputs for the active tab
view. Repeated filter changes send local values and draw from that frame. A new
frame or scope supplies a fresh input to the worker.

Tab Send uses a mixed handler to submit text and clear the current tab's draft.
The clear appears while the durable request is pending. A refusal restores the
captured local text. A transport retry uses the same submitted text and event
ID. The durable message appears after commit.

## Templates and Topics search

Topics shows the latest 50 cards by activity. **Show more…** adds 50 cards to
your window and **Show fewer** resets it. The server remembers the preference
for your session actor across tabs and reloads. Search uses its own result list.

All four workloads declare their screens in the same TSX sources that define
their durable behavior. The server returns the verified template descriptor in
`/api/first`. The browser uses scalar, conditional, keyed-list, and verb
bindings without loading the legacy layout bundle. The executable plan and its
stored identity are independent of the display descriptor.

FabriChat and Topics use the fixed, host-provided presentation adapters in
`src/render/presentation.js`. FabriChat uses the authorized room label and local
thread selection, and mounts replies for the open thread. Opening a new thread
focuses the reply field for a writer. Opening an existing discussion or reading
as an observer focuses its heading. Closing the thread returns focus to its
message. Topics uses local selection and its existing authenticated public
search and older-topic detail endpoints. These capabilities are limited to the
corresponding built-in catalog entries. Installed templates can bind their
verified projections and verbs. The adapter verifier bounds template nesting. A
large open FabriChat thread still shows its full authorized reply list.
Checklist binds the original `cf-input` for an exported form argument. Lunch
Poll also binds its three vote colors to the registered cf-button. FabriChat
opens a thread with a lazily registered cf-checkbox and persists the placement
setting for its sender.

A fresh profile can open `?role=reader` for a read-only session. Readers can
view chat threads and navigate rooms available to the session. Topics search is
available to both roles. It queries the server's public title and body index and
treats the last term as a prefix. Starting or clearing a search clears the
selected topic, and Clear search returns to the board.

`test/first-screen-probe.cjs` records JavaScript response bodies and encoded
bytes from Chromium's network events for each workload in a cold profile. The
packaged check verifies gzip delivery and records the HTTP body length, decoded
source length, and encoded transfer including response headers. It asserts one
authenticated `/api/first` response before the first authoritative layout of
each workload. That response establishes or finds the session, includes the
authorized view and any prediction input, and includes a personal room's title
when allowed. Scoped updates begin after the first render. A browser that loses
the stream marks a retained public screen stale and disables submission until a
fresh authoritative snapshot arrives. Private screens clear while disconnected.
Drafts are held in the current tab.

The Wasm worker starts on the first predictable gesture. The probe reports
browser-observed JavaScript bytes and the local layout endpoint. The approved
byte ceiling, first Wasm entry budget, and reference measurements remain
separate.

## Cold FabriChat room over the delay proxy

Run the existing M0 socket relay against a standalone release and a disposable
room. Each observation waits for the database to park, opens a fresh Chromium
profile with an existing writer session, and establishes a connection before
navigating to the named room. The probe records the time to focus the authorized
composer, the time to its first trusted input event, and browser resource
timings. It verifies the typed draft and the latest seeded message. It accepts
30 or 120 messages. These fixtures contain plain messages. Author badges,
embedded pattern messages and reference hardware remain separate requirements.

```sh
python3 -B runtime/core/server/tests/cold_room_probe.py /path/to/release --messages 30 --samples 20
```

A named shell can preload the first response for an existing session on a simple
startup pattern path. The first endpoint still authenticates the scoped cookie.
A new or expired session uses the ordinary serialized bootstrap, and navigation
or reconnect drops an unused preload. The focused browser and API check covers
those fallbacks and canonical encoded addresses. On an authenticated numeric
item address in the session cookie’s scope, the initial document also includes
the selected item and first discussion page. A short alias outside that cookie
scope loads the same data from the scoped API.

```sh
python3 -B runtime/core/server/tests/cold_room_preload.py /path/to/release
```

## Compiled Lunch Poll over the delay proxy

Build the row server in release mode and run the browser probe from the
repository root with the pinned Chromium installation.

```sh
node runtime/row-client/test/lunch-proxy-probe.cjs \
  runtime/core/target/release/commonfabric-row-server /path/to/results.json 300
```

The probe creates a disposable database and uses ten joined voters, ten options,
and three distinct browser processes. A local forwarding gateway preserves the
server's origin and routes each browser through the M0 TCP relay. The probe
checks every subscriber's authoritative winner, tally, revision, and own
selection after each cast, recast, and untimed reset. The results distinguish
local predicted feedback, visible server acknowledgement, the designated second
viewer, and the last of all three viewers. Smaller runs omit percentiles
according to the sample requirements.

This is a loopback diagnostic of the compiled host. It exercises the local
session authority and requested SQLite sync configuration. The raw results keep
reference stable-media qualification, production CFC parity, a history sweep and
a matched current-runtime control outside the run.

On a named board, a topic card links to `/<space>/top/N`. A same-tab click keeps
the board subscription and session open. A fresh board row or search hit
supplies the title and body preview while the detail read supplies the
discussion and available actions. Returning to the board restores its scroll
position and resumes a suspended search. A new tab or reload requests the
addressed topic with the board in its first authorized response. Fragment entry
points use `#topics?number=N`.

## Components in the original screens

M8.3 calls for bindings to the registered elements. A local inventory starts at
the original Lunch Poll main, FabriChat room and manager, Home and Topics main
modules. It counts static JSX tags in each entry and its same-directory imports.
Components behind cross-directory children such as the Home profile picker and
FabriFile, dynamically selected views and the surrounding shell need their own
inventories. Counts refer to tag names, not rendered instances.

| Original screen            | Distinct tags | Registered JSX tags in this slice                                                                                                                                                                                                                                                                                                  |
| -------------------------- | ------------: | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Lunch Poll                 |             7 | `cf-button`, `cf-image`, `cf-input`, `cf-profile-badge`, `cf-screen`, `cf-theme`, `cf-vscroll`                                                                                                                                                                                                                                     |
| FabriChat room and manager |            21 | `cf-alert`, `cf-blob-link`, `cf-button`, `cf-cell-link`, `cf-cfc-authorship`, `cf-checkbox`, `cf-copy-button`, `cf-empty-state`, `cf-file-input`, `cf-heading`, `cf-hover-card`, `cf-hover-reveal`, `cf-hstack`, `cf-image`, `cf-input`, `cf-profile-badge`, `cf-screen`, `cf-submit-input`, `cf-text`, `cf-textarea`, `cf-vstack` |
| Home                       |            12 | `cf-alert`, `cf-button`, `cf-hstack`, `cf-input`, `cf-screen`, `cf-space-create`, `cf-space-link`, `cf-tab`, `cf-tab-list`, `cf-tab-panel`, `cf-tabs`, `cf-vstack`                                                                                                                                                                 |
| Topics                     |            20 | `cf-alert`, `cf-avatar`, `cf-badge`, `cf-button`, `cf-card`, `cf-cell-link`, `cf-code-editor`, `cf-empty-state`, `cf-field`, `cf-heading`, `cf-hstack`, `cf-input`, `cf-markdown`, `cf-profile-badge`, `cf-screen`, `cf-select`, `cf-submit-input`, `cf-text`, `cf-theme`, `cf-vstack`                                             |

All four originals use cf-button, cf-input and cf-screen. The compiled Checklist
binds cf-input on demand. FabriChat loads CFCheckbox for its per-actor thread
preference, with one message key shared by both placements. Its host handle
supports draft writes, reset, IME composition and one submit per gesture. Its
authored accessible name belongs on the registered element. The three Lunch Poll
vote colors bind the original `cf-button` to an exported cast verb. The browser
first mounts a native button, then transfers the current row and keyboard focus
when the component loads. A failed component download leaves the native action
usable. Each button posts one vote for a click, Space or Enter. The packaged
browser probe measures its decoded and gzip sizes at first layout. Matching the
original card layout can proceed independently of components that need host
services, such as profile badges, cell links, space creation and authorship
displays. Their binding needs the corresponding host identity, navigation or
authorization contract. The complete Kept collection contract and trusted
gesture evidence for arbitrary verbs also remain open.

### Opening a screen by its address

Open `/default/top/2884` to read topic 2884 from the single-space server. On a
directory server, the first segment is the configured space name. A topic link
opens a standalone discussion. Back to board opens the board, and browser Back
and Forward revisit the previous screens. Clicking a card keeps the current
board and its subscription alive. The card supplies a preview while the client
reads the selected discussion. Returning to an unfiltered board reuses its
current cards. Opening the address in a fresh tab includes the selected topic in
the first authorized board response. Existing hash links continue to open.

Installed patterns open at `/<space>/<workload-slug>`. Home generates a
FabriChat member link for a personal or shared room. The server resolves the
room against the current session on each read. A copied link keeps the same
address when a room is renamed. A visitor needs membership to read a shared room
and the owner's local identity to read a personal room. The directory name
`spaces` retains its existing `/spaces/spaces/` entry point.

The template renderer can sum up to eight numeric fields in an authorized
projected collection with `sumRows`. It accepts safe integers and returns an
empty value for malformed input or overflow. `civilDate` formats an ISO civil
date or an integral Unix day with an explicit UTC presentation. `calendarField`
reads the date or timezone already published by the host for the authorized
view. A browser's timezone does not shift the displayed day.

### Reviewed pattern styles

A packaged entry can name its reviewed stylesheet at
`row-patterns/playable/<workload>.css` in the source catalog. The build adds the
file to the existing `/style.css` payload under a CSS scope. An authorized
template descriptor selects the matching scope on mount. Navigation clears it
before presenting a different workload. Locally installed artifacts have no
stylesheet registration capability. This path is for static release assets.

A template can mark native `details` with `data-mount-on-open=""` and a leading
`summary`. The renderer mounts the remaining controls when the disclosure opens
and disposes them on close. An authored form with
`data-close-details-on-reset=""` closes its containing disclosure after a
successful receipt resets the form. When the interaction leaves focus on the
closed form, focus returns to its summary.

Startup links supply title and renderer hints. The authorized first frame always
supplies the checked descriptor. An authored template mounts directly. A
descriptor with a null template mounts the generic projected rows and verb
forms. A retained artifact below its catalog presentation floor requires an
operator upgrade before the browser opens it.

An exact executable digest and field-lock revision may be declared in the
release catalog as eligible for same-document stale display for the active
writer. The host checks the declaration against the verified program and its
public relations. The browser keeps the authoritative view in memory during a
disconnect and disables writes. Navigation, a refused read, or a change of actor
clears it. Readers, private views, and room instances clear on disconnect.
General FabriChat, Topics, Home and installed patterns also clear until a fresh
authorized render.
