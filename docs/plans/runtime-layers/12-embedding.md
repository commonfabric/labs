# Another pattern's page appears inside yours by a reference in the template

`<section>{s.recipe}</section>` shows the recipe, whether it belongs to this
space, another space or another server. If the person may not open it, or its
server is down, that place says so and the rest of the page works. This carries
out statements 3, 4 and 12 of the guide.

**Decided by the owner:** Spaces and connected servers are treated alike. A page
reaches another server through its own server, so the page's policy keeps
`connect-src 'self'`.

**Assumes:**

- Opening an instance is a send: its address goes to the server that stores it
  (check 5 of the guide). The recipients are the operators of that server and
  whoever may see who opened the instance. `admits_server` (plan 9) decides
  about the whole server, and says yes unless the operator blocked it.
- An outer pattern may cover or shrink an inner one. Only a press is protected
  (CLIENT-65). Otherwise the part needs a rule about drawing.

## Today

A _part_ is an instance shown inside another one. The core is the WebAssembly
engine in the browser's worker.

| Way | Example | Evaluated by | Delivered in | Drawn by | Limits and failures |
| --- | --- | --- | --- | --- | --- |
| 1. A sub-pattern applied in the template | `<Row item={x} />`, `TemplateNode::Application` | The server of the page, `collect` in `server/src/exec_core/mounts.rs`, with the outer instance's rows | The page's subscription, as a list of `Mount` | The page's core and renderer, in a slot | Depth 16, counted with the instances around it in all spaces and on all servers. The place of a part that fails or is too deep says "This item is not available." A limit the parts reach together in the browser refuses the page |
| 2. A pattern passed as a value | An application whose target is `SubPlanTarget::Reference` | as 1 | as 1 | as 1 | A lookup or input that only the part declares: the part stays empty. Any other failure affects only its place, as in way 1 |
| 3. A reference to an instance | `{member}`, `TemplateNode::MemberView` (LANG-84), a wish for an instance, a spread of an instance (`delegate_mount`) | The server of the page, for each part, at each change of the page or of any part | as 1 | as 1 | Works in one space only. If the target is in another space, removed, private, deeper than 16, in a cycle, or has no `[UI]`, its place says "This item is not available." and the rest of the page works (`undrawn`) |
| 4. `className="cf-inline-space"` with an address in `aria-label` | Home's default profile | The server of the part | A subscription of its own | A second worker, core and renderer: `watchInlineSpaces` in `shell/src/row/panels.ts`, `mountPattern` in `lib-shell/src/row/mount.ts` | Shows nothing for the same space. `localSpace` refuses another server. "Inline space unavailable." and "Retry" |

Paths under `server/`, `exec/`, `kernel/`, `abi/` and `verify/` are in
`runtime/core/`, the others in `runtime/`. Panels of the shell are not parts.

Facts that decide the design:

- **One session covers all spaces of a server** (CONN-12): one socket
  (`identityConnections` in `shell/src/row/entry.ts`), and one position for each
  space in `BrowserCore` (`exec/src/client/mod.rs`).
- **What one commit changes arrives in one frame** (`batch.deltas` in
  `server/src/directory/routing.rs`), except views evaluated in the background.
- **A trusted control works only in the page's own template.** Three tests in
  `client/src/host/row-client-host.ts` (lines 525, 572, 1013) expect one
  subscription. In way 3 the evidence names the outer instance. In ways 1 and 2
  the instance is right, but `review_action`
  (`server/src/directory/application/windows.rs`) looks for the control in the
  outer plan only, and `review_path` skips `Application`. It works in way 4,
  where each part has a host of its own.
- **The outer pattern cannot read what a person types in a part.** `#dispatch`
  in `client/src/render/renderer.ts` ignores `input`, `change`, `submit` and
  `cf-*` events of elements inside.
- **The server can send the address of a part** in place of its view
  (`release_parts` in `exec/src/client/views.rs`), if the session has the
  feature `parts` (CONN-7). A `subscribe` can ask for the page of an instance,
  without a view number (`Choice` in `protocol/src/protocol.rs`). No client uses
  either yet.
- Reading exports (`s.recipe.title`) across spaces works by another path
  (`compose_projection`), which this plan does not change.

## Target

**An instance is evaluated where it is stored, and the page subscribes to it
there**, in the same space, another space or on another server. The outer page
delivers only the reference.

| Question | Answer |
| --- | --- |
| Who evaluates | The server of each instance, for this person's own session. Ways 1 and 2 stay in the page's delivery, because they are rows of the same instance |
| How a part arrives | One subscription for each part, over the page's one session with its own server. For a part on another server, that server passes the messages on in both directions. It neither evaluates nor stores the view |
| How the client combines | The root of the part's template is inserted at its place in the outer template. One document, one renderer and one core, for all spaces and servers |
| How an event finds its instance | By the subscription whose template holds the element. `space` and `instance` come from there, also in the evidence of a press |
| Which presentation | `[UI.web]`, `[UI]`, or the instance that a spread delegates to: `web_view(plan).or(delegate_mount)`, as `collect` chooses now |
| Values of the tab | A field is identified by its instance, so the same instance shown twice has one draft |
| Branches and history | A part in the same space uses the branch or position of the page. Another space shows its present state |

**The place** is an element `<cf-part>`, a block with `role="group"` and the
part's `[TITLE]` as its name.

| State | What the place shows |
| --- | --- |
| Not opened yet | Nothing. It has 4 rem of height, and the name says "not loaded" |
| On its way | Nothing for 300 ms, then "Loading…" |
| Refused, not found, unavailable, or the reference is not for this person | The sentences of plan 1, such as "Waiting for the bakery's server." |
| The address may not go to that server, or 256 parts are open | "Open", as a link |
| No `[UI]`, the instance is already open around this place, or depth 16 | The title, as a link to the instance |

If a focused part disappears, the focus goes to its place.

**What the outer pattern can do:** choose the part, place and size it, cover it,
leave it out, and read its exports. Inherited styles reach the part (theme,
color, font size, `visibility`), so it can make the text unreadable. A click
handler around a part also runs for a click inside it, with its own arguments.
**What it cannot do:** read what the part shows or what a person types there,
send events in its name, or get a press for it. An author who does not trust a
part wraps it in an element with `contain: paint`, so that it cannot draw
outside. Only a popover of a library component still can.

**Whether the address may go there.** The address that is opened is a value.
`admits_server` (plan 9) says whether this server talks to that one at all. If
not, the place says that the server is blocked. In `release_links`, where the
server already asks the kernel about a link that leads outside, `may_open` asks
whether the people who may see who opened the instance may have this value. The
labels are those of the reference, of its row and of the condition that chose
it. The same is asked in one space. If the answer is no, the place shows "Open",
and pressing it is the person's own act. The page has the address, because this
person may read it, but "Open" has no `href`, so nobody is contacted before the
press.

**Parts far from the screen are not opened.** The page opens a part when its
place is within one screen of the visible area, or gets the focus. A place that
is not open is in the tab order. After it opens, the focus stays on the place,
and the next Tab goes into the part. An open part stays open. The browser does
not find or print the text of a part that is not open.

**What no longer exists:** `cf-inline-space`, a worker for each part, and the
evaluation of other instances inside a page's delivery.

## Changes

| Change | Needs | Size | Tests | A person notices |
| --- | --- | --- | --- | --- |
| 1 | Nothing. Check first whether an event for a handler that a sub-pattern owns passes the comparison of plans (`application/event.rs`, line 2318). | +750, −90 | `client/test/renderer.test.ts`; `client/integration/trusted.browser.test.ts`: a press commits in the second subscription, in a sub-pattern in the third row, and in a pattern passed as a value. Its evidence is refused for another row, subscription or instance. | A trusted button in a sub-pattern works |
| 3 | 1, change 1 of plan 1 | +950, −120 | A new `parts.browser.test.ts` in `client/integration/`: the same instance, space, server and another server as a parameter; one part refused while others work; a cycle; Tab opens a part below the screen; a part arrives while the person types; of 200 cards only those near the screen open. | Parts from other spaces appear, and one that they may not open says why |
| 4 | 3 | +70, −330 | The converted one | The profile appears sooner, and one kept in Home itself appears at all |
| 5 | 4, and measurements for 1 and 20 parts in one space: the time to a full first screen and the bytes for one change are not worse than before. Not at the same time as change 9 of plan 5. | +150, −1,500 | Rewrite `nested_member_mounts_reuse_verified_providers_on_main_and_branch` in `t_tgt_15.rs`, both `directory_delivered_member_view_…` in `routing.rs` and `exec/tests/execution/slots.rs` for two subscriptions. `cf read` prints the address of a part. | A page with many parts reacts faster |
| 6 | 3, change 6 of plan 9 | +700, −30 | Those of change 3 with another server, which stops and returns; the browser connects to the page's server only; a press in a part counts there, and its evidence is refused for another instance; without a valid statement nothing is passed on; in a part, a picture opens, an upload is stored by the other server and its event is accepted there, a video starts in the middle, and a guest loads its files; a person without access gets the same answer as for a missing file. | A page from a friend's server appears in theirs |
| 7 | Nothing. A trusted control inside such a part needs 1 | +900 | The four cases above | A list row can remember that it is unfolded |

1. **A press names the place where the control was drawn.** _Which
   subscription:_ the mount of a root carries it (`Change::Mount` in
   `exec/src/render/mod.rs`, `abi/src/browser/render.rs`,
   `client/src/render/change.ts`), with `RenderEvent` and the target of
   `onReview`. `#review`, `#reviewPress`, `#reviewReady`, `files` and
   `onSpaceAct` use it, and the three tests for one subscription go. A shared
   editor already takes its subscription, its instance and the path around it
   from the lookup that a press uses (`BrowserCore::locate`). The title and
   `cf-url-param` stay with the page's own. _Which applied sub-pattern_ (ways 1,
   2): the evidence adds the path from the root, a template, a row and a slot
   for each level, as `Mount` and the address of an editor have them.
   With `editor-occurrence` a person can edit in the instance's own view,
   including its conditions and lists. Editors in applied patterns stay
   read-only until change 7.
   `ReviewLabels` (`client/src/trusted/interaction.ts`) keeps labels for each
   mount. `review_path` follows `Application`, and `review_action` evaluates the
   sub-pattern for that row, as `collect` does. The instance is always the one
   of the subscription, so `Renders` keeps no list of embedded instances. Plans
   3 and 7 need this change.
3. **The page opens parts.** Repair first: an instance whose label cannot be
   read counts as one whose readers are unknown, so that the page asks before it
   opens it. Today it counts as one that nobody watches (`watchers` in
   `server/src/exec_core/mounts.rs` and in
   `server/src/directory/application/bindings.rs`). `client/src/host/parts.ts`:
   `Parts` observes the places and calls `subscribe` and `unmount`.
   `#destination` in `renderer.ts` returns the place for the root of a part. The
   page treats all parts alike: it subscribes to each address over its one
   session. The server answers "not supported yet" for an instance on another
   server, until change 6. `contain` becomes a permitted style
   (`client/src/render/css.ts`, `verify/src/css.rs`). Two limits that protect
   memory rise to 256: `max_subscriptions_per_session` (64,
   `server/src/queue.rs`), and `MAX_PLANS` (32, `exec/src/client/mod.rs`,
   `abi/src/lib.rs`), still within `MAX_INSTALLED_BYTES`. `remove_subscription`
   releases plans that nothing uses.
4. **Home uses a reference.** In `patterns/system/home/main.tsx`,
   `{chosen.target}` replaces the element with the class. Delete
   `watchInlineSpaces`, `MountInline` and `inlinePatterns` in `entry.ts`.
   Convert the test in `shell/test/row-assets.test.ts`.
5. **Remove the evaluation of parts in a page.** The arm for `MemberView` in
   `collect` and in `mounts_instances` (`exec_core/window.rs`); `Member`,
   `Source::member` and its two implementations (`Windows` in `mounts.rs`,
   `DirectoryWindows` in `application/windows.rs`); `applied`; the entries for
   instances in the list `undrawn`, which stays for sub-patterns (change 7);
   `shows_members` in `exec_core/demand.rs`; `ChildKey::Member` in
   `exec/src/render/composition.rs`, `client/slots.rs` and
   `client/projected.rs`. Then `exec/src/client/member.rs` and
   `server/src/directory/application/member.rs`: events of the outer page no
   longer need rows of parts (`with_source`). Older sessions get
   `update-required`.
6. **Parts on another server.** The page's server passes on what the page sends
   for a space on another server: subscriptions, windows and events with their
   evidence. It passes the answers back. A router does the same today for the
   servers behind it (`server/src/interconnect.rs`): it splits one session into
   a stream for each space. _Files_ take another way, because the page sends
   them as HTTP requests: `/api/upload`, `/api/upload/address`, `/api/fetch` and
   the files of a guest (`server/src/http.rs`, `client/src/render/files.ts`,
   `client/src/guest/mount.ts`). Each names its space. If another server stores
   that space, these handlers send the request over the stream for files of
   `cf-peer/1` and answer with what comes back. Change 7 of plan 9 needs the
   same stream, and whichever lands first adds it. The token of the page's
   session is checked by the page's server and goes no further. The page's
   server also downloads the picture at an address, once the other server has
   said that the person may store files there, and passes on the bytes. The
   other server checks the person's access and its own limits, and issues the
   receipt that the event carries. For all of this the page's server presents
   the `CarriedSession` that the page signed, with itself as `through` (plan 9,
   change 6). Before the address leaves, it asks `admits_server`, and asks the
   other server, without naming the person, whether the target shows who is
   present. The other server asks `admits_server` about the page's server. The
   evidence of a press counts there as on the instance's own page. The page's
   server can read what it passes on. If it cannot reach the other one, only the
   places of those parts say so. `connect-src 'self'` stays in
   `server/src/page_policy.rs`. The list of origins stays too: a page that
   another host serves uses it (CONN-20).

7. **A sub-pattern keeps state of its own** (ways 1 and 2). Measured on 23
   December with a server and the core of the browser, for one part that counts
   clicks:

   | Field of the part | `PerSession` | `PerUser`, `PerSpace` |
   | --- | --- | --- |
   | Its own, with or without a handler | works | the part is not drawn, `invalid_arguments` |
   | Passed in, only shown | works | works |
   | Passed in, and a handler of the part writes it | the press is refused, `policy` | the part is not drawn, `unknown_handle` |

   The core refuses the first answer. `captured_world` in
   `server/src/exec_core/mounts.rs` gives a part no inputs of its own, and no
   code creates its state. The rest of the page works, and the place of the part
   says "This item is not available." (`undrawn`). On a page that can show
   instances, the server draws the part of the last row. A press on it then
   changes nothing: the event names the plan of the part, the server answers
   `plan-changed`, and the page is loaded again without a message. Three pull
   requests:

   - _b:_ a handler of the part writes a stored field that the page passes in.
     The rules of that field decide. Depends on the branch
     `claude/child-session-state-66b773`, which keeps the `PerSession` state.
   - _c:_ state of its own, as LANG-54 and DATA-36 to DATA-42 have it, outside a
     list and in each row of one. Each row names the row or the instance that it
     belongs to and the place that applies the sub-pattern, in the scope that
     the field declares. A row that is missing reads as the defaults and is
     written by the first write. Removing the owner removes the state. A state
     row has the label that its field declares, joined with the existence label
     of its owner, so nobody learns of a row that they may not know. The save
     compares the declarations with the stored state in the same pull request.
     Depends on b and on the comparison of stored rows for created instances at
     a save. This change also makes the server serve the shared text of a
     sub-pattern. Until then `ExecSpaceCore::editor_stream` answers
     `End::Unsupported` for an address with a path.
   - _d:_ the same in computed lists, and for a pattern that a value chooses.
     Its state also names that pattern, so another choice starts with the
     defaults, and the first one finds its state again. Depends on c.

   _Tests:_ the cells of the table for two people, after a reorder, a filter
   that hides and shows the row, a reload, and after the owner is removed. A
   counter of a recipe that Ben may not know shows him nothing. A rating that
   the pattern declares private stays private; `PerUser` alone promises nothing.

**Later, after measuring:** the server could send the first parts with the page,
as `server/src/session/first_view.rs` does for the opening page.

## Stored data and running clients

Stored rows and plans stay. In the repository only Home uses the class; another
pattern with it shows an empty element until its author writes the reference.
Open pages of an older build work until change 5, and then reload.

## Cost

Counted from the code. V parts are near the screen.

| | 1 part | 20 parts |
| --- | --- | --- |
| Today, way 3 | 1 subscription. A change evaluates the page and the part | A change in any part evaluates 21 views |
| Afterwards, opening | 2 subscriptions | 1 + V, at most 21 |
| Afterwards, a change in a part | 1 view, and the page's if it reads an export of the part | the same |
| Round trips until the part is there | 2, today 1 | 2, today 1. Opening other spaces runs in parallel |

Today's costs, measured once each by another session at a6f2a32092, in a debug
build on a busy computer, with all parts in one space. Only the first part
changes. "Root" is the page at the root of the space.

| Parts | Page | Opening | One change | Processor time of the server for one change |
| --- | --- | --- | --- | --- |
| 1 | root | 10.8 KB | 0.6 KB | 23 ms |
| 1 | other | 10.7 KB | 0.5 KB | 25 ms |
| 10 | root | 15.6 KB | 1.3 KB | 32 ms |
| 10 | other | 14.9 KB | 0.6 KB | 62 ms |
| 100 | root | 63.7 KB | 7.8 KB | 121 ms |
| 100 | other | 57.2 KB | 1.3 KB | 323 ms |

With 200 cards, V is the same, for example 12, until the person scrolls. Each
open part keeps its space open on the server. Measure 1, 20 and 200 cards, in
one space and in as many: time until the first screen is full, server CPU and
bytes for one change, and memory for each open part in the browser and on the
server, also with 100 people. If that is too much, the page closes parts that
are far away.

## Risks

| What could go wrong | What prevents it, or shows it |
| --- | --- |
| The outer pattern covers "Share with everyone" with a drawing of "Next" | CLIENT-65: no evidence from a covered or transparent control. All parts are in one document, so one test finds it. Way 4 has this gap today |
| The server that delivers the page reads the parts that it passes on, and delivers the script, which can press at the part's server | The owner decided that a server that a person opens may speak for them (plan 9), and plan 9 names this under its risks. `admits_server` only blocks a whole server |
| Many parts on other servers load the page's server | It passes messages on without evaluating them, and the limit of 256 parts holds. Measure the processor time and the delay with 1 and 20 such parts |
| A component around a part puts its text into an event of the outer pattern | Change 5 of plan 3 gives such an event the limits of every element inside the component. That has to include parts, whose labels are in their own subscription |
| Page and part show different moments for a short time | Only if they are in different spaces, or one is evaluated in the background. A pattern that needs one moment reads an export |

## Specification

- CLIENT-41: "The page subscribes to each instance that it shows, over its
  session with its own server. That server passes on the messages for an
  instance on another server. The page's own delivery holds the reference." The
  sentence about plans in the same response goes, and so does the one that the
  text is the same whether an instance is missing, refused or failed.
  T-CLIENT-40 changes.
- LANG-84: it holds for an instance in any space on any server.
- Module 09: the place and its states, opening near the screen, the cycle rule,
  the path in the evidence, and the interface in `subscribe`.
- `docs/common/patterns/compiled.md`: "Show another instance".
- CFC §13.13: opening an embedded address is a send to these recipients.
