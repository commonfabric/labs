# Client and rendering

Module 09 of [the runtime](README.md). It says what runs in a
browser: the browser host and the core beside it, the messages between a
client and a server, how a template becomes elements and how deltas change
them, how a person's own gesture shows before the server answers, how a first
screen arrives in one response, and how a trusted action and a guest frame
work. It also says how a native application draws the same views in web
views with the core in its own process, and what a widget of such an
application is given. Review it with knowledge of the shell, the renderer,
and the `cf-*` component library.

## Scope

This module covers the client side of every end-to-end target in
[Targets and measurement](01-targets-and-measurement.md#end-to-end-targets).

It leaves to other modules:

- what an author writes in JSX, to [Pattern language](02-pattern-language.md);
- the encoding of a template in a plan, to
  [Compiler and plan](03-compiler-and-plan.md);
- the transport, sessions, and authentication, to
  [Server host](11-server-host.md);
- which rows a subscription returns and how a delta is computed, to
  [Queries, views, and rules](07-queries-views-and-rules.md);
- every label decision, to [Labels and policy](08-labels-and-policy.md);
- streams from sinks, to [Effects and agents](10-effects-and-agents.md).

## Design

### The browser host

A client is two parts. The _browser host_ is TypeScript on the page's main
thread, in `runtime/client/`. The core's WebAssembly build runs in a
dedicated worker.

- **CLIENT-1.** The browser host does five things. It carries bytes between
  the socket and the core. It applies the core's change lists to elements. It
  binds the `cf-*` components to holes through handles. It turns DOM events
  into events for the core. It hosts guest frames.
- **CLIENT-2.** The browser host holds no meaning. It parses no row,
  evaluates no function, computes no view, and decides no label. Everything
  it draws is a value the core or the server gave it for a numbered hole.
- **CLIENT-3.** The host enters the core once per server message, once per
  gesture, and once per frame, through the entry points of
  [Core execution](04-core-execution.md#the-entry-points): `deliver` for a
  `first` or a `frame`, `submit` for a gesture, and `tick` for a frame. A
  gesture takes one more `tick` when CLIENT-11 requires a paint before it.
  Each entry passes one buffer and returns one buffer. No entry is made per row,
  per hole, or per element. A counter outside the core counts entries, as
  TGT-5 requires.
- **CLIENT-4.** The core reads no clock. The host passes the current time
  with each `submit` and each `tick`.
- **CLIENT-5.** Unmounting a view calls `unsubscribe` with its subscription.
  Closing a session calls `unsubscribe` with the session, which ends all of
  its subscriptions.
- **CLIENT-6.** The host turns the core's strings into JavaScript strings
  with the decoder the `abi` package supplies, which keeps every code unit
  (CORE-24).
- **CLIENT-7.** The core in the browser holds the session's _confirmed
  rows_, which are the rows the server sent for its subscriptions with the
  positions they are current at; its pending events; the state of each
  mounted view; the session-scope partitions; and the plans it has
  installed, by hash. A mounted view keeps all of this when its connection
  ends, and continues with it on the next session (CONN-15), so a draft in a
  session-scope field survives a lost connection for as long as the page
  stays open. The server evaluates some of the views that read such a field,
  and a new session starts without its value. So does a view of a new version
  of the pattern (CLIENT-26). The `subscribe` that continues a view carries
  the values that the tab gave to its session-scope fields, encoded as in an
  `event`. The server evaluates the `first` with them. These values carry no
  labels. For a field that the server reads, the client leaves out a value
  that refers to a row or whose field does not protect it at least as strictly
  as its label. When the session ends, the client forgets such a value. For
  a field that only the browser reads, the tab keeps the draft and sends
  typed text only if both the field and the value are public. This lets a
  new version move the view to the server. When the session ends, the tab
  also forgets a reference that reads as absent because its row is missing
  (DATA-15), even in a field that no view reads. The tab keeps, but does not send,
  values that are too large for the message, and a value that an event of the
  same instance may have replaced, if the event has no outcome yet or ended
  without the client knowing which value it left. If it leaves out a value, or
  sends one, the
  `subscribe` names no positions, because changes alone would not correct a
  view that shows it. The server checks each value against the plan of the
  `first`. It drops a value that an edit in that plan could not have sent
  and keeps the other valid values. The fields of an embedded pattern are
  not carried. A view of a branch ends when its connection ends. A client
  that keeps a replica holds the confirmed rows, the
  plans, the pending events, and the session-scope partitions in it as well,
  across sessions ([Client replica](30-client-replica.md)).
- **CLIENT-8.** The browser build is the one CORE-16 defines: the function
  representation, the operation library, the kernel, the plan verifier, the
  executor, the memory image, and the entry points, from the same source as
  the server's build. It has no server host and no sequencer. It has the
  SQLite binding, which it uses for the client's replica and for nothing
  else (REPLICA-2). Confirmed rows are held in the memory image, and in the
  replica where the client keeps one. The core verifies a plan before it
  installs it, as the server does, when it receives the plan and again when
  it loads the plan from a replica.
- **CLIENT-9.** Templates bind to the components that `runtime/ui` registers.
  There is no second set of elements under the `cf-*` names, and no mapping
  from a component's name to a plain HTML element.
- **CLIENT-10.** Changes that follow from a person's own gesture are applied
  when the core returns them, and are not held for the next frame. Changes
  that come from the server are collected and applied once per frame, or
  before a gesture where CLIENT-11 requires it. The page can change after a
  person made a gesture and before the core takes it, because of an update, a
  new baseline or an earlier gesture. The gesture then uses the values that
  the page showed when the person made it, as long as its element still stands
  for the same row and view. If the element has gone, for example because the
  conditional part around it closed, or stands for another row or view, the
  client refuses the gesture for lack of evidence and tells the person that
  the page changed. The client keeps the earlier values of an element for as
  long as a gesture that was made on them can wait. It forgets them as soon as
  the element stands for another row or view, or the person may no longer read
  a value of the row (CLIENT-21), and then refuses a gesture that needs them.
  If the person loses a right in a view, for example because they left an
  audience, the client forgets all earlier pages of that view. A new policy or
  grant position alone is no reason to forget them, because most of them take
  nothing from the person. Any other row that leaves the page stays in the
  earlier pages until the client forgets them, and a gesture on it is refused.
  This holds for a gesture with evidence too. CLIENT-65 says which delivery
  its evidence names. A gesture that a separate confirmation follows counts as
  made at the confirmation, and the server refuses it if the control then
  stands for another action or row than the one that the person reviewed.
- **CLIENT-11.** A text field's editing state stays in its component. A handle
  carries the field's value in and out under the component's debounce. A value
  that arrives from the core does not replace text a person is composing. It
  also does not replace text that the field has not reported yet, whoever
  caused the value: another person, a button, or the server's answer to an
  earlier edit. This holds for `cf-input`, `cf-textarea`, `textarea`, and an
  `input` in which people type. The value waits until the field reports the
  text or the person leaves it. There are two exceptions. A refused press can
  put the value into the field (CLIENT-65). And if only a reviewed
  `cf-submit` reports the text, no value waits, because the press discloses
  the value that the text replaces, and the person has to see it. A native field with only `onChange` reports
  its text when the person leaves it, and an `input` also on Enter. A submit
  reports the text of a component too. If the person leaves a field that has
  nothing to report, for example because they restored the text, the field
  shows the value. A browser also sends a `change` when the person leaves a
  field whose text the core replaced after their last edit. The client does
  not report that text, because the person did not enter it. In these fields
  and in a `select`, a value does not replace newer text with older text
  either. The server's answer to an edit shows the field as that edit left it,
  and the person may have typed more. While an edit is unanswered, or a later
  gesture whose immediate result wrote to the field, a value that comes from
  the server waits. When the last of these answers is applied, the field shows
  the latest value. The core's immediate result for the last edit, or for a
  gesture after it, does not wait once the field has reported its text
  (CLIENT-10). If the answer to the last edit says that a value is not kept
  (CALL-31), the page may have the only copy of the text. If the person is
  still in the field and it shows that text, or what the core's immediate
  result made of it, values from the server wait until they leave the field or
  it reports another text. While an edit is unanswered or the field keeps
  unsaved text, the client paints what the core received before a gesture
  before submitting that gesture, because the
  reply contains both. When a view waits for a new baseline, that paint is not
  possible, and the text field values in the reply wait too. A composition
  counts as an edit when it starts and when it ends. A value that waited for
  it is applied after the field has reported the composed text, so the value
  cannot replace that text first. Not every browser sends an event for the
  text that a composition leaves in an element with `onInput`, so the client
  reports that text itself. When a person leaves the field and no event has
  ended the composition, the client ends it, so that this text and what they
  type in the next field are sent. The binding of a text field is required to do
  three things, and where a kept component does not, the component is changed.
  It neither submits nor replaces text while an input-method composition is in
  progress. It shows a value that arrives from the core, a reset to the empty
  string included, when the component's property already holds that value and
  only the inner field differs. It delivers one event for one gesture, for a
  component that today sends both its own event and a native one.
- **CLIENT-12.** The first screen has a combined budget of 470,000 gzip
  bytes for WebAssembly and client JavaScript (CORE-17). Gzip each executable
  separately and sum the sizes. JavaScript includes the shell, browser host,
  components and worker. Count the worker once. Report the combined decoded
  size alongside the compressed total and the actual network transfer.
  WebAssembly has its own limit of 250,000 gzip bytes, and CORE-17 states the
  higher ceiling that fails a build. JavaScript has limits of 220,000 gzip
  bytes and 750,000 decoded bytes. The time from fetching
  WebAssembly to first entry has a separate budget. The build is loaded
  with the shell, compiled while it streams, and cached under its hash.
  Fault codes are static identifiers, and the build carries no formatting
  code for faults or for debugging output.
- **CLIENT-13.** Any page that ships with the runtime, a demonstration
  included, opens its session and authenticates the way the product does.

Behavior is claimed for this module only where a browser test exercises it
against the registered components (T-CLIENT-1).

### A native host with web views

A native application that draws a pattern's views is an engine client
(CONN-1). Where it draws them with the `cf-*` components it draws them in
web views, and the parts of the client are placed differently from a
browser's.

- **CLIENT-117.** Such an application has a _native host_ and, in each web
  view, a _render host_. The native host runs in the application's process.
  It holds the core's native build, the session, the signing key, and the
  replica, and it does what CLIENT-3 to CLIENT-5 and CLIENT-7 state of the
  browser host and its worker. No web view holds a core, a socket, or a
  replica.
- **CLIENT-118.** A render host does four of the five things of CLIENT-1.
  It applies change lists to elements, binds the `cf-*` components to holes
  through handles, turns DOM events into gestures, and hosts guest frames.
  It carries no bytes between a socket and a core, because it has neither.
  CLIENT-2, CLIENT-9, and CLIENT-11 hold for a render host as they are
  written for the browser host. A render host is the browser host's
  rendering code, bound to the native host where the browser host is bound
  to its worker.
- **CLIENT-119.** A render host's files are files of the application, from
  the same build as the core the application links. A web view loads them
  with no request to a network. A view therefore opens with no connection
  (REPLICA-13), and a render host never draws for a core of another build.
- **CLIENT-120.** A render host sends the native host one message per
  gesture. The native host enters the core with it and answers with the
  change list of the prediction, which the render host applies when it
  arrives (CLIENT-10). The native host sends a render host the changes that
  come from the server as one message, at most once per frame. Each message
  is one buffer. No message is sent per row, per hole, or per element. The
  native host counts the messages in each direction beside the count of
  entries that CLIENT-3 requires.
- **CLIENT-121.** The native host sends a render host a message of server
  changes only after the render host has reported the one before it
  applied. It takes the render host's changes from the core when it sends,
  so everything that changed in the meantime is in that one message. A web
  view that is not painting reports nothing and is sent nothing. When it
  paints again it is sent one message that brings it current.
- **CLIENT-122.** One core serves every web view of a reader in the
  application, and the application is one client instance (REPLICA-53). It
  has one session, one memory image, and one queue of pending events for
  the reader. The core records which render host holds each mounted root
  and gives the native host the changes of each render host apart. A
  template is registered with each render host that draws it. A profile is
  a reader of its own (IDENT-12), with a core and a replica of its own.
- **CLIENT-123.** A view that the application draws with its own controls,
  and not in a web view, is given its values by the same core in the
  process. It crosses no bridge and opens no session of its own.
- **CLIENT-124.** No web view holds a private key, a delegation, or a
  session's token. The native host signs every event, burst, and seal. It
  makes the requests that go outside the socket: a render host asks it for
  a guest's file by plan hash and specifier (CLIENT-105) and gives it the
  bytes of an upload, and the native host sends the request with the
  session's token.
- **CLIENT-125.** The native host keeps each guest frame's label
  (CLIENT-75), from what it sent the render host for that frame. A render
  host states the frame an event or a presence value came from, and the
  native host applies that frame's label before it predicts the event or
  sends it.
- **CLIENT-126.** The surface of CLIENT-73 is drawn by the render host,
  outside any pattern's box. When a person confirms in it, the render host
  reports the action node, its target path, and the facts of the gesture.
  The native host takes every other field of the evidence of CLIENT-65 from
  what the core gave that render host: the template hash, the disclosed
  values, the rendered positions, and `render_seq`. It then signs the
  evidence. A render host's report cannot change what the evidence says
  was shown.

### Widgets and extensions

An operating system starts an application's widget, or an extension such
as a share sheet, in a process of its own, for a short time, and in some
places while the device is locked.

- **CLIENT-127.** A widget or an extension is not a client. It links no
  core, opens no session, holds no key and no delegation, and does not
  open the replica.
- **CLIENT-128.** The application gives a widget a _snapshot_: a file, in
  storage the application shares with the widget, that holds the values
  the widget draws and the time they were written. The application writes
  a snapshot whole, in place of the one before it, when the values change,
  and then asks the operating system to draw the widget again.
- **CLIENT-129.** A snapshot holds public values only. A value is public
  where its label has no confidentiality and the `everyone` entry of its
  space gives a role that reads it (SPACE-11). A label with no
  confidentiality is not enough, because a value with none is governed by
  the roles of its space. The native host checks every value before it
  writes, the label with the kernel and the entry from the member relation
  it holds, and a value it cannot decide is not public. Where any value is
  not public it writes no snapshot and removes the one before it. The
  reason is that a widget is drawn where no session decides who is
  looking.
- **CLIENT-130.** A widget sends no event. A gesture on a widget opens the
  application at an address (ADDR-21), and the application acts there as
  the client it is.
- **CLIENT-131.** The application removes a snapshot when REPLICA-40
  removes the rows it was written from. When a person signs out, it removes
  every snapshot of that reader with the replica.

### The protocol

The transport and the session are [Server host](11-server-host.md)'s. This
section fixes what a client and a server say to each other once a session is
open. Every message is framed with its kind, its length, and tagged fields
that a reader can skip
([CONN-6](17-connection-and-compatibility.md#features)).

| Message | Direction | Carries |
| --- | --- | --- |
| `subscribe` | Client to server | A subscription number, the instance and the exported view, the view's parameters, a window (a cursor and a count), and the hashes of the plans the client already holds (for a view that continues, SERVER-18); from a view that continues on a new session, also the tab's session-scope values (CLIENT-7) |
| `window` | Client to server | A subscription number and a new cursor and count |
| `unsubscribe` | Client to server | A subscription number. A client that stops waiting for a read of one answer sends it too (VIEW-41) |
| `event` | Client to server | A client event identifier, the instance and the handler, which is an exported verb or a bound handler, or the instance and an input that holds a verb reference (CORE-108), the owning row where the handler belongs to a sub-pattern applied per row, the arguments, the session-scope values the handler reads, the client event identifiers it depends on, an optional `sealed_burst` descriptor when sealing or replaying an open micro-frame burst (CLIENT-115, CALL-2), the session's `session_slot` and per-space `event_seq`, and the event's inline ML-DSA-65 signature (or signed gesture evidence where the action is trusted, CLIENT-65, CLIENT-112) |
| `micro` | Client to server | A 16-bit `session_slot`, a 16-bit session-local `burst_slot` (bound on the burst's opening frame to the 32-byte `space_digest` of SPACE-1, the 32-byte `plan_hash`, a single target's `DATA-17` identifiers and handler, a 16-byte `burst_id` retry key, optional `after_burst_id`, and opening `created_at_ms`), a consecutive per-burst `burst_seq` (`1..=max_unsealed_frames`), the canonical `abi`-encoded argument or durable-anchored text delta of a `speculative-coalescing` edit, and a 16-byte session keyed hash, with no request identifier (CLIENT-113, SERVER-8) |
| `seal` | Client to server | The 32-byte `space_digest` (SPACE-1), `session_slot`, `burst_slot`, `burst_id`, optional `after_burst_id`, `plan_hash`, opening `created_at_ms`, `to_seq`, the burst's chain head digest $H_{\text{to\_seq}}$, `sealed_at_ms`, and one ML-DSA-65 batch signature (CLIENT-115) |
| `first` | Server to client | The response to a `subscribe` (and a slow-session resync, CONN-18): the plans the client lacks, and the hashes alone of those that its `open` named (CONN-8), the confirmed window rows and support rows at the durable positions, a filled change list, and for a maintained subscription (without `once`) an optional `provisional_snapshot` with its `provisional_rev` when speculative overlays touch the window (VIEW-93) |
| `frame` | Server to client | A session sequence number, positions, the confirmed deltas of every subscription that changed, any provisional live deltas, byte-equivalent seal promotions, provisional reverts, or `burst_expired(burst_id)` writer notices (VIEW-93, CLIENT-114 to CLIENT-116), the plans the client lacks for rows those deltas add, and the outcomes of this session's events that those positions include |
| `released` | Server to client | A subscription number and the positions the client holds for it. The server no longer keeps the subscription current, and the client keeps its rows ([REPLICA-28](30-client-replica.md#holding-more-than-is-shown)) |
| `refusal` | Server to client | A subscription number and the uniform refusal of LABEL-33, or the bound a read reached and its value (READ-20), or that the server cannot run the plan of an instance the session may see (LIFE-98) |
| `stream` | Server to client | Display-only values for one hole, as [Effects and agents](10-effects-and-agents.md#streaming) defines |
| `present` | Client to server | A room, named by a subscription that reads it, the field, and the owning row. The label of the value. The session's value for the room, or none to clear it (CLIENT-95) |
| `presence` | Server to client | A room, and each entry that changed since the last such message to the session: its number, its principal, and its value, or its removal. Or that the session may not read the room, or that its entry is not relayed (LABEL-106, SERVER-59) |
| `save` | Client to server | A request identifier, the space, a bundle, the compile's options, optionally the hash of the plan the client expects ([LIFE-54](13-lifecycle-and-migration.md#saving-a-pattern)), and for an installing save (without `check`, LIFE-66) its `client_event_id`, `created_at_ms`, `session_slot`, `event_seq`, and inline ML-DSA-65 signature (`"cf-save-v2\0"`) |
| `saved` | Server to client | The response to a `save`: the diagnostics, and where the compile reported no error, the hash of each plan, the lock as the compile changed it, and the outcome of the event that installed them |
| `source` | Client to server | A request identifier, the space, and the hash of a plan |
| `bundle` | Server to client | The response to a `source`: the plan's source record, its bundle, and its debug section, or a statement that the plan has none |
| `challenge`, `open`, `welcome`, `refused`, `renew`, `renewed`, `closing` | Both | Opening, keeping, and ending a session ([Connection and compatibility](17-connection-and-compatibility.md#opening-a-session)) |
| `resolve`, `resolved` | Client to server, and back | A canonical address, and what it designates ([ADDR-14](18-addresses.md#resolution)) |
| `describe`, `described` | Client to server, and back | An instance, and its interface ([READ-4](19-interface-and-reads.md#describing)) |
| `outcome`, `settled` | Client to server, and back | A client event identifier and its target, and the event's recorded outcome or its state ([CALL-18](20-invocation-and-outcomes.md#finding-an-outcome-again)) |
| `create`, `created` | Client to server, and back | A genesis, and the space it made ([SPACE-5](21-spaces-and-membership.md#what-a-space-is)) |

A `subscribe` may also carry the flag `once`
([READ-10](19-interface-and-reads.md#reading)), a projection (READ-11),
and a branch ([LIFE-70](13-lifecycle-and-migration.md#administration)).
A page does not know the plan of an instance that it shows (CLIENT-41), so a
`subscribe` may name the export `[UI]` instead of a view. The server then
chooses the view that a page shows for that instance, `first` states it, and the
request is refused if the instance has none. It also says whether a private
value selected the instance.
Under the feature `replica`, a `subscribe` may carry the hold's kind, the
plan hash and the generation and positions the client holds, an extent, and
the flag `held`, and a `window` may carry an extent
([REPLICA-16, REPLICA-23, REPLICA-24](30-client-replica.md)). A
`save` may also carry a client event identifier, a condition, the flag
`check`, and a branch (LIFE-64 to LIFE-70), and `saved` and `bundle` state
the lineage's revision (LIFE-63). An `event` may name a branch.

- **CLIENT-14.** Server messages to one session carry consecutive sequence
  numbers. The client applies each exactly once and in order. It drops a
  number it has already applied. On a gap it stops applying and subscribes
  again from its confirmed positions.
- **CLIENT-15.** A set of positions is one position per scope partition the
  subscription reads: the space's, and the viewer's own user partition.
- **CLIENT-16.** The outcome of an event and the delta that holds its writes
  arrive in one `frame`. The client removes the pending event and applies its
  confirmed writes in one step, so no row is counted twice and none is
  missing between the two. While another space that the page reads is in
  use, the outcome comes first and the delta follows.
- **CLIENT-17.** The client event identifier is the retry key of
  [Store and commit](06-store-and-commit.md#events). Independent cores on
  one session use distinct subscription identifiers in their event
  identifiers, so the same gesture ordinal in two mounts cannot produce
  the same retry key. The host does not reuse a subscription identifier
  for another mount during that session. On the same session, a client
  resends an unacknowledged message as signed (CLIENT-24). Across a
  reconnection (CONN-15, CONN-16), once the client has verified no
  unjournaled restore gap could cover the retained `sent_generation` (from
  the space's `first` on this session, or by querying `outcome` under
  CALL-18 first when unsubscribed or when `sent_generation` cannot exclude a
  gap), it re-signs and sends its unacknowledged ordinary events in order
  with the same identifiers and retained logical invocations (CALL-10), while
  for any uncertain reviewed action it always queries `outcome` first
  (CALL-18) without re-signing old gesture evidence
  (CLIENT-112): applying the recorded outcome if settled, waiting if
  admitted and not yet synced, presenting the action on the refreshed
  confirmed surface for a fresh gesture only when `settled` proves the
  action never ran (`created_at_ms >= trimmed_before_ms` with no unjournaled
  restore gap, CALL-18), and transitioning to `Unknowable` (CALL-10)
  otherwise.
- **CLIENT-18.** A client names a row only by an identifier the server sent
  to that session. The server keeps, per session, the set of identifiers it
  has sent. An event that names any other identifier is refused before a
  handler runs, with the refusal a missing identifier gets. The exception is
  the event's target instance, which the server tests against the session's
  role and bound (IDENT-17).
- **CLIENT-19.** A message carries the identifiers its own rows need and no
  others.
- **CLIENT-20.** A row sent to a client carries label identifiers in a
  numbering local to the session, with the dictionary entries the session
  lacks. Each entry is redacted for that viewer as the specification's rule
  on the confidentiality of label metadata requires (§4.6.4). The client
  uses them to give a prediction the verdict its handler would get, and for
  the check of CLIENT-55. The server remains the authority on every durable
  decision.
- **CLIENT-89.** The native client's labeled reads and subscriptions expose
  kernel labels for the view, each row's existence and each field. A delta
  that omits a row label leaves it unchanged. A verb reply or lookup exposes
  the released result or refusal detail label (CALL-28), and a description
  exposes the instance existence label (LABEL-100). An absent observation
  has no label. A person can join and compare labels across their sessions
  on one deployment. A redacted atom compares by the host's stable opaque
  commitment. Presenting the commitment grants no access. The host derives
  a deployment key from its signing seed. It commits to each hidden atom
  with HMAC-SHA256 over `cf-redacted-atom-v2`, a zero byte, the byte length
  of the issuer's DID as a big-endian unsigned 64-bit integer, the UTF-8
  DID, a zero byte and compact JSON for the kernel atom in declaration
  order. Each issuer has distinct commitments (CLIENT-20). The same rule
  applies to dictionary entries, inline projections and observations.
- **CLIENT-21.** When the policy position or the grant position of a space
  advances, the server evaluates delivery again for each open subscription.
  Rows the viewer may no longer read are removed by a delta. The core drops
  them from memory, and the host drops any copy it cached.
- **CLIENT-22.** A subscription ends when its session ends. The server host
  calls `unsubscribe` with the session and does not wait for a message from
  the client.
- **CLIENT-23.** A `window` message moves a list's window. The server answers
  with a delta from the old window to the new one, found by a seek in an
  index.

- **CLIENT-86.** No `first`, `frame`, or `stream` message carries a
  bundle, a module, a source record, or a debug section. The server sends
  them only in a `bundle` message, in response to a `source` request that
  names a plan by its hash, and only to a session that may read its
  source (LABEL-96). The bytes of a first screen are the same whether the
  plans it carries have bundles or not.
- **CLIENT-87.** The browser build holds no compiler (CORE-106). A client
  that edits a pattern sends its bundle in a `save`, and shows the
  diagnostics of the `saved` message at their locations. A `save` can be
  answered `busy`, as SERVER-53 states, and the client sends it again
  after the stated time.
- **CLIENT-88.** A shell that is given a space's address and nothing
  more shows the view of `~root` (ADDR-9, READ-2), which designates
  nothing where the space has no root. Where the instance it opens is
  unavailable (LIFE-98), the shell says so and that its data has not changed,
  and offers no other root. It keeps asking at growing intervals, and opens
  the page once the instance runs. The shell draws no profile, no
  chooser, and no list of what a home offers. Each of those is a view
  of a pattern, shown where a pattern's view places it.

An event ends in one of five outcomes, and the client acts on each.
[Invocation and outcomes](20-invocation-and-outcomes.md#what-an-outcome-holds)
states what a committed outcome and a refusal carry:

| Outcome | Sent when | What the client does |
| --- | --- | --- |
| Committed | The event's handler ran and its batch is durable | Removes the pending event and applies its confirmed writes, in the one step of CLIENT-16 |
| Refused | A handler, a label check, or an earlier refusal in its dependencies stopped it | Removes the pending event and its dependents and shows the reason (CLIENT-48) |
| `fault` | The core faulted on the event, as [Server host](11-server-host.md#faults) describes. The outcome names no cause. | As for a refusal, with a reason that says only that the action failed. It does not send the event again. |
| `busy` | The space's queue is full, too many events of the space or of the session wait already (XSPACE-66), an earlier event of the session has to come again first (SERVER-21), the principal is over the bound of LABEL-59, or the event reads another space, such as the viewer's home, that is in use or cannot be read at the moment (SERVER-21). An event that waits for a copy from another server follows XSPACE-66. The outcome says when to retry. | Keeps the pending event and its prediction, and sends it again as CLIENT-24 describes |
| `plan-changed` | The space moved to a new plan and the verb no longer accepts the event's arguments or runs through another handler (CALL-8), as [Lifecycle and migration](13-lifecycle-and-migration.md) describes | Removes the pending event and its dependents, and loads the new plan as CLIENT-26 describes |

- **CLIENT-24.** After a `busy` outcome the client waits the stated time and
  sends that event again, with the same client event identifier. For five
  seconds after the outcome, and in the last second of the stated time, each
  later event of the same space waits with it, so that a short delay changes no
  order. In between, the client sends each later event that can run before every
  event that waits (CLIENT-139). The others keep waiting. When the stated time
  has passed, the client sends the events that wait in the order in which the
  person made them. An event the server had already admitted returns its
  recorded outcome. The server answers `busy`, and not a refusal, to an event
  that depends on one it answered `busy`. An event that waits delays no event to
  another space, also while the client asks for outcomes after a reconnection
  (CALL-18). A stated time ends with its connection, because the server can have
  been restarted to repair what the event waited for. On a new connection the
  client sends the events and opens the views that were `busy` at once. Once an
  event has had no outcome for ten seconds, the shell names its space, or the
  person's home while the server cannot open that (SERVER-65). It says how many
  events wait, and whether the server cannot open the named space now. If it
  can, the text says that the space is busy or waits for another space, because
  a `busy` does not name the space that an event waits for. A person can discard
  the oldest one there. The client then removes that event and its dependents as
  after a refusal, and sends the others. The server can have committed a
  discarded event before the discard, and the page then shows its result.
- **CLIENT-136.** The shell sends a gesture's events at most 16 ahead of what
  the server has read. The server reads the messages of a session in the
  order they were sent, so a reply to an event shows that it has read every
  event sent before it on that connection. Later events wait and are sent as
  replies arrive. The bound also covers the events that are sent again after
  a `busy` or a reconnection (CONN-15). A person who types or holds a key
  faster than the space answers therefore falls behind and catches up. The
  server holds 32 unread messages for a session, and ends the session with
  `restart` when another arrives. A page that closes first sends as many of
  its waiting events as fit into these 32 beside the messages that close its
  views. Events beyond that are lost with the page, and so are those that wait
  after a `busy` and those without a connection. While the page holds such an
  event of a person, the shell lets the browser ask them before they leave.
- **CLIENT-25.** A `subscribe` or a `window` can also be answered `busy`
  when a space is over its memory budget, or when a space that the view
  reads, such as the viewer's home, is in use or cannot be read at the
  moment. The client keeps what it shows, marks the view as loading, and
  asks again after the stated time. A `busy` that names the `subscribe` of
  an open view ends that view, for example because its space moves to
  another server, or because a commit made the view reach a bound that the
  viewer may be told (READ-20). The client then subscribes again in the same
  way. The other views of the session stay open. A page whose own space the
  server cannot open asks again until it opens, and says so after ten seconds.

  When a mounted view receives a refusal with a bound for its `subscribe`,
  the client removes what the view showed, says which limit was reached,
  and keeps the subscription. A retry brings the values of the tab and their
  provenance from that request until the view opens again. For views served
  through the engine queue, the server keeps the subscription as one of the session's
  subscriptions, until the session ends, the client sends `unsubscribe`, the
  session has no free subscription for it, or the person may no longer read
  the space. When a commit changes, adds, or removes a row of the view's own
  pattern that this person may read completely, the server sends one `busy`
  that names the refused `subscribe`, and the client subscribes again after
  the stated time. The server evaluates a refused view for no other reason.
  It waits after an evaluation that reached a bound for twenty times as long
  as the evaluation took, but at least one second and at most one minute, so
  that one view takes only a small part of the time of its space. The `busy`
  states what is left of this time, or one second if less is left. A
  `subscribe` of the same view and window that comes from the session before
  the time is over is answered with `busy` and what is left, and evaluates
  nothing. A change within this time can therefore take up to one minute to
  bring the view back, because the server cannot tell without an evaluation
  whether the view is within the bound. The client subscribes at the end of
  the time even if nothing else changes. A new session does not wait.
  A projection made directly by the directory ends at the limit and needs
  a new subscription. Other changes, such as one to an
  instance of another pattern or the passing of time, send no `busy`. Neither
  does the removal of a row from a long collection that the server has not
  loaded, because it cannot tell who could read the row.
- **CLIENT-26.** After a `plan-changed` outcome the client subscribes again,
  naming the plans it holds, and the `first` message carries the new plan.
  The client uses the same subscription identifier. The new view replaces
  the open one.
  Views whose template hash changed are mounted again. The client does not
  send the refused event again, because the action the person took was
  drawn by a plan that no longer applies. It tells the person that the
  action was not applied. An update of the pattern also ends its open views,
  and the client subscribes to them again in the same way. A view can end for
  another reason, such as a lost access. The server then refuses the new
  subscription, and the client removes the view. The values that the
  tab gave to its session-scope fields stay with the instance, because a field
  keeps its number in every version of the pattern
  ([DATA-6](05-data-model.md)). A field that nobody edited shows the
  default of the new version. The client shows a value only if the new version
  still has the field with the session scope and its type takes the value, and
  the server applies the same rule to the values of the `subscribe`. An event
  that is unanswered during the update changes these fields as it does
  without one: if it commits, its writes replace the values that the person
  gave before it, and if it is refused, the values stay. The elements of the
  view are made again, so the focus, the place of the caret, and what a person
  opened or scrolled are lost. If the new version has no place for a text that
  the person typed into a field of the instance that the view shows, the
  client says once that a typed text could not be kept.

  When a save moves the instance to another plan, the server can end the
  open view with `busy` (CLIENT-25) or close the connection with `restart`.
  The client subscribes again after the stated time or when it reconnects.

### Templates and holes

JSX compiles to a _template_, and a plan carries one representation of it.
The server, when it fills a first frame, and the client both read that
representation.

A template holds:

- a static tree of elements and constant attributes;
- numbered _holes_, each with the view column it reads, the value's type, and
  a sink class that follows from the element and attribute it fills, as
  [the render boundary rules](../cfc-render-boundary-composition.md) define
  for the Cell renderer. A row numbers record fields and enum cases, so a hole
  that gives a component such a value also carries their names. The plan
  verifier matches the names to the type, and the client restores them before
  the component receives the value. The engine names the case of an enum in
  Markdown's `content` itself, because the release check reads that text;
- _regions_, each of which switches between sub-templates on a value;
- _lists_, each over a view with a window, keyed by the identity of the row
  or of the derived element;
- _event bindings_, each naming a handler, a verb reference, or a field
  reference (LANG-56), the expressions that compute its arguments from
  the row the binding sits in, and optionally a condition, which is a
  value of the view: while it is false the element sends no event for
  the binding;
- _applications_ of other patterns, each resolved to that pattern's plan with
  its inputs bound, or, for a pattern reference, to the plan the reference
  names when the site runs (PLAN-88).

- **CLIENT-27.** Every hole names a column of its view's row type, and the
  plan verifier checks the name and the type. Two holes that show different
  values read different columns.
  Text, an attribute and the value of a native control receive the scalar a
  person sees: a string literal union gives the name of its case, and a union
  of scalars gives the value it holds. The client gives a component property
  the same scalar from the names its hole carries, except that a union with a
  principal keeps its case number. A reviewed action discloses those same
  characters (CLIENT-65), and a pattern test reads them in text and in
  accessible names (LIFE-81). The row keeps its typed value for event
  arguments and region selectors.
- **CLIENT-28.** A template has no placeholder. A JSX expression the compiler
  cannot lower, an event attribute it does not support, an attribute value of
  a type the component does not accept, and a component it cannot resolve are
  each a compile error at their location.
- **CLIENT-29.** A JSX element that names an imported pattern is an
  application. The compiler resolves the pattern, binds its inputs, and links
  its template.
- **CLIENT-30.** An event binding's arguments are computed by the core from
  rows. The host supplies only what a person entered through a component's
  handle. One event can carry arguments of both kinds. No closure from the
  pattern runs on the main thread. A press, release or move
  of a pointer on a native element supplies its place as fractions of that
  element's box. The host supplies no place for an activation without a
  pointer, and the argument's optional field is then absent. It does not
  supply the size of the element, which follows from the values shown there,
  or the pointer's place in the window, from which the size can be calculated.
- **CLIENT-143.** A drop sends the row that the person dropped as a reference
  that the core resolves itself. The core accepts it only where a value that it
  drew on this page for this person is that row, in any part of the page, and
  takes the value with the label that it has there. It gives one answer to a
  row that exists and is not shown, to a row of another type, and to a row that
  does not exist.
- **CLIENT-134.** A template sets only the attributes listed for its
  element. Every element and component takes `class`, `id`, `role`, `slot`,
  `style`, `title`, `data-*` and `aria-*`, except `aria-activedescendant`,
  `aria-flowto`, `aria-modal` and `aria-owns`, which change how a screen
  reader presents elements outside the view. Every HTML element also takes
  `lang` and `dir`. The others are listed for one element at a time, and an
  unlisted attribute is refused twice: a space does not take a new plan that
  sets one, and the renderer does not write one. A space verifies its stored
  plans each time it opens, so a plan it already holds still loads, without
  the effect of such an attribute. The list is one file, and a test compares
  both checks with it. So an attribute that opens or covers an element,
  moves focus, fetches, names another element, or picks a window has no
  effect until it is added on purpose. Examples are `popover`,
  `popovertarget`, `command`, `commandfor`, `referrerpolicy`, and `target`
  on an `area`. A component takes its remaining values as properties, and
  the renderer lists those for each component.
- **CLIENT-137.** A drawing is an `svg` element with the shapes `g`, `path`,
  `circle`, `ellipse`, `rect`, `line`, `polyline` and `polygon`. It has its own
  list of attributes: geometry, `transform`, paint, opacity, `role`,
  `aria-label` and `aria-hidden`. It has no event, link, style, text or
  reference to another resource. A region and a list inside a drawing hold shapes only, and no
  template is used both inside and outside a drawing. Every attribute except
  `role` can have a computed value.
  - The compiler and the verifier check a literal, and the renderer checks every
    value with the same rules. One list of examples tests both.
  - A computed value passes the clearance check of CLIENT-62 like any other
    attribute. If the renderer then refuses the value, it leaves out that one
    attribute and names it. The rest of the drawing stays.
- **CLIENT-138.** A `transform`, in a style or in a drawing, has at most eight
  calls. Each one moves, scales or turns in the plane. In a style, `transform`
  and `transform-origin` take literal numbers with units and no custom property,
  and a `transition` can name them. In a drawing, the numbers have no unit. One
  list of examples tests the verifier and the renderer. A `transform` gives a
  view no more reach than `position:absolute` with a size and a `z-index`: a
  dialog of the host opens in the browser's top layer, which no style of a view
  moves, scales or covers. The shell keeps a view in a layer of its own, below
  the shell's navigation and messages.
- **CLIENT-31.** The host builds one HTML template element per template hash,
  clones it to mount an instance, and finds each hole once, by its path in
  the tree.
- **CLIENT-32.** No view tree is stored, on the server or on the client. A
  mounted view is a template, the rows of its subscriptions, and the
  elements.

The core tells the host what to change with a _change list_: one buffer of
commands per entry.

```rust
enum Change {
    Mount { instance: u32, template: PlanHash, parent: HoleRef },
    Unmount { instance: u32 },
    SetHole { instance: u32, hole: u16, value: Value },
    SetRegion { instance: u32, region: u16, arm: u16 },
    ListInsert { list: ListRef, key: Key, before: Option<Key>, item: u32 },
    ListMove { list: ListRef, key: Key, before: Option<Key> },
    ListRemove { list: ListRef, key: Key },
    Rekey { list: ListRef, from: Key, to: Key },
    ListReason { list: ListRef, reason: Option<UnavailableReason> },
    Refused { event: Option<ClientEventId>, reason: Reason },
    Ended { subscription: u32 },
    ViewRefused { subscription: u32 },
}
```

- **CLIENT-33.** `ListMove` moves the existing element. `Rekey` changes the
  key of an existing element, also in the places of the sub-patterns in it.
  Neither removes an element and creates another, so focus, selection, scroll
  position, and text being composed stay with the item. `ListReason` says why
  a list has no rows (VIEW-79), and without a reason that it can be computed
  again. The host shows a text for a failed list and nothing for one that is
  pending or syncing. `ViewRefused` (browser tag 16) withholds one
  subscription's drawing. Its place shows the refusal until the server gives
  it a fresh drawing. `Ended` (tag 17) names a subscription the server
  refused. The host shows the reason in the reply. A refused window keeps the
  confirmed rows. Neither emits `Refused` (tag 8), which carries the reason
  for an action and its identifier if it was sent.

### Lists and windows

- **CLIENT-34.** A list subscribes to a window of its view. The client mounts
  the rows of the window and a fixed number beyond each end. The number of
  mounted items and the number of rows the client holds do not depend on the
  size of the collection. A client that asks for an extent or an input hold
  holds more, within the bounds the server states
  ([REPLICA-23, REPLICA-26](30-client-replica.md#holding-more-than-is-shown)).
- **CLIENT-35.** Scrolling sends a `window` message. The client holds no copy
  of the whole collection and builds no index over it, except under an
  input hold, where it holds the view's input set in its replica with the
  plan's indexes and evaluates the window itself (REPLICA-8, REPLICA-9).
- **CLIENT-36.** A list's key is the row's identifier, the occurrence's
  identifier where a collection may hold a row twice, or the derived
  element's identity of DATA-41.

### Sub-patterns in lists

A sub-pattern applied to each row of a list is one plan (D8), and its state
is rows, as [Data model](05-data-model.md) defines. On the screen it is one
instance of the sub-pattern's template per item.

- **CLIENT-37.** A mounted item is identified by the site that applies the
  sub-pattern and the identity of its row (DATA-41). Where a value chooses
  the pattern, the identity also includes that pattern (DATA-77). Its state
  is read from the state relation by that identity and is never kept in the
  element. When the server draws a chosen pattern, it keeps that part's
  session fields on the connection. A press that changes them goes to the
  server, which uses the fields it read for this mount.
- **CLIENT-38.** State follows the row through a reorder, through leaving and
  entering the window, and through a remount.
- **CLIENT-39.** An event from an item names the verb and the owning row. Two
  items of one list that bind the same verb send events for different rows.
  When the connection needs the stored row identifier, a gesture on an item
  waits for unanswered events of the same instance that preceded the item's
  appearance. One of them may have created the row, even if a filter first
  showed it later. The browser applies their answers before entering the
  gesture, and later gestures wait behind it. A connection that accepts the
  creating event and allocation site can send the gesture with that
  dependency (CLIENT-44).
- **CLIENT-40.** A session draft of an item is a row in the session
  partition, keyed by the site and the owning row. A trusted action's
  bindings in an item belong to that item's row.
- **CLIENT-41.** The page subscribes to each instance it shows over its one
  session with its own server (CONN-7, `parts`). The page's delivery holds
  the reference. Each subscription asks for the page of the instance and
  draws its own plan's template at that place. A part in the page's space
  shares its branch. Other spaces show their present state. The server
  answers that opening an instance on another server is not supported yet.

  A place is a block (`cf-part`) named by the part's title, with role
  `group`. It starts four rem tall, named "Not loaded" and in the tab order.
  It opens within one screen height of the visible area or on focus and
  stays open until removed. After 300 ms it says "Loading…" until it gets
  an answer. Focus stays on the place as it opens. The next Tab enters the
  part. When a focused part disappears, focus returns to its place.

  A missing or refused instance and one that cannot run affect only their
  place. The surrounding pattern cannot read the message or the contents.
  A reference that needs the person's permission and a subscription over
  the limit of 256 show an "Open" link. A missing view, a cycle on the path
  to that place or a depth past 16 (including applied sub-patterns) shows a
  link with the title when known. Two places showing the same instance
  share its session fields.

  An applied sub-pattern (LANG-54, LANG-89) that cannot be drawn for this
  viewer says "This page does not exist, or you cannot open it." at its own place. The server
  draws a sub-pattern with stored scalar fields of its own. Each application
  reads the fields of its place and owning instance or row (DATA-36). Where
  the server draws the sub-patterns of a page, a value that only they read
  can arrive in the sub-pattern's own window alone. The page's column is then
  empty and keeps its label. A session
  field can appear beside the instances the page shows. The server draws its
  declared initial value when the page supplies none. A browser that
  draws the parts itself also cannot draw one with a handler that writes a stored
  field that the page passes to it (LANG-59). An output of a sub-pattern that
  the page reads as a value shows nothing where the sub-pattern cannot be drawn
  (LANG-92). If a sub-pattern gets a row, and the person may not read a field of
  it, the field lacks required integrity, or it is a person's own and not loaded,
  only that field is withheld. A sub-pattern that does not read the field is drawn.
  The browser gets no value and no reference of the field. It learns that the field
  is unavailable, so that an optional one does not read as absent.
  Applied sub-patterns share the browser's budget. The server gives each
  a limit of its own and logs the plan and view that contain a sub-pattern
  it could not draw. A stored reference to a pattern that its space no longer
  has shows nothing (DATA-78).

  The server sends the canonical address with the server, space and instance
  and a mark that says whether to open it or ask first. The address carries
  the labels of the reference. A person who may read it gets it even when
  the instance is deleted or they may not read the instance. A place with
  no readable address shows "This page does not exist, or you cannot open it." An absent optional
  reference leaves its place empty. Sessions without `parts` receive
  same-space mounts in the enclosing view.
  If the instance's pattern shows who is present, opening it tells the readers
  of its space that the page has the reference. The page then opens it without
  asking only if those readers may read everything that selected the place: the
  reference, the rows and regions that hold it, and the values that a
  sub-pattern received. If nobody sees who opens the instance, the page opens
  it.
  The mark also says whether a private value selected the place. The
  subscription for the instance repeats this, because the instance can show
  others. Its page opens those without asking only if nobody sees who opens
  them.

### Pending events

A person's own gesture is shown before the server answers. The client
predicts the result by running the handler, and the server's frames remain
the only source of confirmed state.

- **CLIENT-42.** Confirmed rows are initialized from `first`'s confirmed
  baseline and change only when a `frame`'s confirmed deltas (or a
  byte-equivalent `sealed` promotion, VIEW-93) are applied. Neither remote
  `provisional` overlays nor local predictions ever write to them, so an
  expiry or a refusal cannot leave them wrong.
- **CLIENT-43.** A gesture enters the core as one event. The core gives it a
  client event identifier and runs the event's handler: the same function, by
  the same hash, through the same executor as the server. The handler reads
  the _visible state_, which layers any active remote `provisional`
  overlays on top of `confirmed_rows` and then applies the writes of every
  earlier local pending event in order (CLIENT-114), whereas trusted
  surfaces read `confirmed_rows` alone (CLIENT-51).
- **CLIENT-44.** The core records which earlier pending events wrote
  something this handler read, including rows they created. Those are the
  event's dependencies, and they are sent with it. An event does not depend
  on a pending event it read nothing from.
  An event that carries session-scope values of another instance (CLIENT-53)
  depends on the pending events that changed those values, or the rows of a list
  that it states. They can be events of that other instance. The server accepts
  such a dependency if the event came from the same session.
- **CLIENT-139.** An event can run before an earlier one of the same space if
  neither handler can change what the other reads or changes. The core decides
  this from what the plan states of the two handlers, which its verifier has
  checked ([Declared
  effects](03-compiler-and-plan.md#label-derivations-and-declared-effects)): the
  lists and fields that they read and write. It compares no single rows, so two
  changes of the same field are dependent also in different rows. The plan does
  not state which rows a handler changes. Once it does, the comparison can
  become finer. The core does not run the handlers for this, because the browser
  cannot run most handlers that write stored rows. It counts two events as
  dependent if the plan does not tell. This is so if a handler sends another
  event, creates an instance, or changes a field that a policy of the plan
  names. It is also so if the event belongs to an instance that the page shows
  inside another one, if it goes to a verb of another instance, for an edit of a
  text, and for an event that was kept from before the page was loaded again.
  Events of two instances are dependent if one of them uses values of another
  instance. Two events that both ask for an effect outside of the server
  (EFFECT-1) are dependent. What the earlier event starts after its commit, such
  as an event of a `once` call or a change of a computed value, does not count.
  The later event then runs before it, as an event of another person can. With
  each event the core tells the host which of the earlier pending events it can
  run before.
- **CLIENT-45.** When a frame changes a row that a pending event's handler
  read, the core runs that handler again on the new visible state, and then
  the pending events after it. A pending event is never carried forward as a
  stored copy of the rows it once produced.
- **CLIENT-46.** A row a prediction creates has a provisional identifier
  that is local to the page, because a client cannot mint the identifier
  the server will (DATA-19). The same holds for a row that the client
  computes for a view, such as a group or a join. These rows keep their
  identifiers when a reconnection starts a new session, so their elements
  stay on the page. When another person signs in, the page starts with new
  identifiers. The outcome of the client event _e_ that created a row lists
  the identifiers the server minted, each with its allocation site and the
  ordinal at that site (DATA-17). The core keeps elements at a site only
  when both runs created the same number of rows there, the confirmed
  values at each ordinal match the predicted values, and all those rows
  have distinct values. Otherwise it removes the predicted elements at
  that site and creates elements for the confirmed rows. The server's
  run can allocate differently from the
  prediction, because another commit changed what the handler read. A later
  event therefore names a predicted row by its cause within _e_: the
  allocation site and the _place_ of the creation. The place is a digest of
  the plan, and of the calls and the arms that led to the instruction. The
  server keeps the place of each row it minted with the outcome in its log.
  A later event that names a place in which the server's run created no row
  is refused with `evidence`, and is never applied to another row. The same
  holds for a place that two rows of _e_ share. Every pass of a loop reaches
  the same instructions, so a row that a loop creates has no place. An event
  can name it once the outcome of _e_ has arrived, and is refused before.
  No outcome that is sent states the place of a stored row, because a place
  tells what the handler branched on. The core therefore cannot tell whether a named row
  exists where no site and ordinal match, and keeps the later event pending
  until its own outcome arrives. A row the server created and the client did
  not predict arrives in the frame.
- **CLIENT-47.** The server runs one session's events for one space in the
  order the client sent them. A dependency that names a client event the
  server has no record of is refused at once. When an event is refused, each
  event that depends on it is refused without running, with a reason that
  says so.
- **CLIENT-48.** On a refusal the core removes the pending event and its
  dependents, computes the visible state again, and returns a `Refused`
  change with the reason, so the view or the shell can show it. A handler
  that ends with a `throw`, or with a library call that refuses its
  argument, when the client runs it refuses the gesture there, and nothing
  is sent. If the prediction read the event time before failing, the
  client sends the event and waits for the server without showing the
  failure or applying any writes. The server time can decide the result.
  The same holds if a label refused a prediction that writes more than the
  tab's own values. The server decides with the labels that it gives the
  arguments. The event still names the earlier events that the prediction
  read from (CLIENT-44).
  A local refusal has the class `handler` and carries the message if
  the clearances of the session and of the display both admit the label of
  the failure and that of the branch it is in. Otherwise it has the class
  `policy`.
- **CLIENT-49.** A prediction covers what the client holds:
  - The plan lists, for each event binding in a template, the lookups its
    handler performs, with the binding's arguments as parameters. The server
    sends the rows those lookups return for the mounted items, cleared for
    the viewer, with the window. These are the _support rows_. They are
    bounded by the window.
  - The server sends a row for prediction only if the clearances of the session
    and of the display admit the row's existence and each of its fields. That
    includes a field which the row lacks. The person can tell a row that arrives
    from one that does not, so the choice cannot depend on a field that they may
    not read. The page opens without the row, and an event that needs it waits
    for the server (CLIENT-50). This does not cover support rows and the rows
    that the page's inputs are bound to. The client cannot decode the page
    without them, so the page is refused if the person may not read one.
  - A connected page can hold the complete rows of a short list
    ([REPLICA-10](30-client-replica.md#holds)). Of a list that each person has,
    these are the rows of this person, and only they count toward its length.
    The server decides this for each view. A view with a value that only the
    server checks, such as a shared text, or with a reviewed control comes
    finished, and the views beside it do not. A value that an input was given
    goes with the row of the instance, under its own label. The row stays on the
    server if an input in it is a link or a reference, because the server checks
    those again at each read. If one row or field becomes unreadable, that same
    frame removes the rows and supplies the finished windows of the views that
    read them. A list goes with every list that its rows refer to. Its optional
    references can still name removed rows, and the server names these rows to a
    session with the feature `removed-rows`, so that the reference reads as
    absent in the browser too (DATA-15).
  - To a session that names the feature `computed-views`, the server states which
    views the page computes. The page keeps sending the session-scope fields that
    these views read, as it does for a finished view, so that the server draws a
    view from the present choice of the tab if the rows go. To a session without
    the feature the server sends a view finished if the page would not send a
    field that the view reads.
  - To a session that also names the feature `computed-links`, a view with links
    can go as rows. The page then decides with the kernel of the server whether
    a link opens (CLIENT-110). Only the server knows the address of a row or an
    instance, so it sends with these views each such address that the person may
    open. A later frame has only the addresses that changed. Until the page has
    the address, for example of a row that it just added, it draws the link as
    its children.
  - To a session that also names the feature `looked-up-values`, a view that
    reads a wish or the fields of another instance can go as rows. The server
    sends the result of the lookup with its label as one more input
    ([REPLICA-60](30-client-replica.md#holds)). It sends the field of an instance
    only if one of the rows of the view, or another looked-up value, refers to
    that instance, and only if the person and the display may read it. The value
    says whether the person may read the field at all, as the view can ask. A
    later frame has only the values that changed. The items of a list among the
    values count as rows of the page. The view comes finished if one of these
    values cannot go to the page. Every such view comes finished if a lookup of
    the page depends on the instance that the page shows, because a press can
    change that instance before the server looks up again. A press waits for the
    server if it puts an instance into a row whose fields the page lacks.
    The page also gets what the server found for the wishes of the handlers of
    its controls, under the same conditions and after the values for the views.
  - To a session that also names the feature `computed-files`, a view with files
    can go as rows, unless a guest gets one of the files. The page then names
    the file when it asks for the bytes (EFFECT-59).
  - To a session with the feature `looked-up-values`, a view that came finished
    can go back to the page with its inputs, once the page may have all of them
    again. Both sides then drop the finished window. On another page, a view that
    once came finished stays so for the rest of the subscription.
  - A view that shows a sub-pattern can go as rows if the browser draws the
    sub-pattern. The sub-pattern then gets its values, each with its label, from
    the view that the page computed, so it also shows a prediction. It keeps its
    elements and the values of the tab when the server saves the row that shows
    it. The view comes finished if it shows an instance, if a value chooses the
    sub-pattern, or if the server draws the sub-patterns of the page because one
    of them needs it. It does, for example, if it writes to a list that the page
    gives it, or reads a field of another instance.
  - Such a page also gets the stored inputs of the handlers of its controls if no
    view that it computes reads them. The server checks these rows in the same
    way. If the person may not read a field of such a row, the page does not get
    the row, and an event that needs it waits for the server.
  - A view stage whose inputs the client holds is computed again by the
    recomputing evaluator.
  - A view stage the server evaluates, such as a count over rows the client
    does not hold, is predicted through its operator's incremental form where
    it has one, applied to the confirmed output.
  - The client holds the state of each `once` or `agent` call without a key that
    a view it computes reads (LANG-136), under an identifier made from the call
    and the row or instance that makes it. A result that the viewer may not read
    is left out of the state, and only what shows that result is unavailable
    (VIEW-79). A query that needs such a result to choose or order its rows
    reads each call whose result the viewer may not read as pending. A viewer
    who may not know that the event was sent also reads it as pending. The same
    holds for a session that reads for a person and may read less than they do.
    Only the server can tell which state belongs to a key, and it has the rows
    that a result refers to. So it evaluates a view that reads a call with a
    key, or a call whose result holds a reference.
  - Where neither applies, the hole keeps its confirmed value until the frame
    arrives.
- **CLIENT-50.** A handler that needs a row or a looked-up value that the client
  does not hold is not predicted. Its event is sent, and its outcome arrives in
  a frame. The compiler reports whether a handler can run from the rows and the
  looked-up values on the page.
  A verb input also needs a binding to such a handler in the parent.
  A scan or lookup by field also needs the complete list. The client
  can use the rows that replace a finished view (CLIENT-49), including
  a complete empty list. A window or support rows alone do not suffice.
  If any list is missing, the client shows none of the handler's writes.
  A handler can read a wish or a field of another instance if the page has the
  value (CLIENT-49). It waits if the lookup failed or still runs, and if the
  person may not read what a wish offers: only the server can treat that as no
  offer. Such a value can be out of date, so the client does not take its own
  run for the result of the event (CLIENT-144).
  A prediction uses the browser time at the press in whole seconds,
  including on replay. The server uses its own clock (SERVER-16).
  Its confirmed row can have a different time and change places in a
  sorted list. A handler that draws a random number waits for the server.
  A write to a field whose policy limits only its readers is predicted, and the
  client checks the label of the value against the policy as the server does
  (CLIENT-48). The client has no evidence of who wrote or approved a value, so a
  write to a field that asks for it waits for the server.
  The client draws the affected lists, summaries and embedded patterns
  from the same copy of the rows with pending writes applied in order.
- **CLIENT-51.** A view inside a trusted surface is drawn from confirmed rows
  only. This includes the selection of its rows and branches. A prediction
  supplies no evidence of authorship to `principalOf`, even where the
  handler copied a value from a confirmed row.

### A press that needs the answer to an earlier one

An event without an outcome can change a session-scope field in a way that the
page does not show yet. A press that used the value on the page would then use
an old one: a second press on "File" would file the same topic twice.

- **CLIENT-141.** A press waits in the core and makes no event yet if an earlier
  event of the page for the same instance has no outcome, and one of these holds
  for a session-scope field that the earlier handler can write:
  - The page computed an argument of the press, or the value that the control
    shows and sends, from the field. The core follows the value back through
    the query of the view, its functions and the rows of its lists. A field that
    only decides which rows a list shows does not count for a control in one of
    these rows, because the person saw the row. Where the core cannot follow the
    value, it takes every session-scope field that the view reads.
  - The handler of the press reads the field, and the client does not know what
    the earlier handler did to it. It knows if its own run of the handler ended
    without a refusal and read neither the clock nor anything the space stores.
    The handler must also be unable to create instances, draw random numbers or
    use the session key (CLIENT-144).

  A sub-pattern can handle a press or typed text itself. The event then waits for
  the outcome of an earlier event that made the row with the sub-pattern, or a
  row that the event names. The server evaluates the page to find the
  sub-pattern, and its row there has the identifier that the outcome states
  (CLIENT-46).

  A press that calls a verb can also wait for an earlier event that has changed
  what the verb reads, in the cases that CLIENT-53 lists. This applies to
  reviewed controls and to handlers that typing calls too.

  An edit between the two presses that gives the field a value ends the
  dependency, because the event before the edit no longer decides the value. A
  press on a reviewed control follows CLIENT-65 and not this rule. Typing waits
  for no field of the tab.
  - _Order._ A later press waits for one that waits if it would wait for its
    event, if it can write a session-scope field which that one uses, or if one
    handler can change a stored value that the other one uses. If one of the two
    calls a verb of another instance, the client does not know what the verb
    uses. The later press then waits, whichever instance of the space it is for.
    All other presses go out at once.
  - _The answer._ When every earlier press has its outcome, or has ended without
    an event, and the page shows the result, the host makes the gesture again.
    The core computes the arguments again from the row that the page shows now.
    It compares those that depend on such a field, and the value that the
    control shows. If they are unchanged, the event goes out with the arguments
    that the person saw and with the session-scope fields as they were at the
    press, changed only by the outcomes of earlier presses. The same holds for
    the session-scope fields and lists of the instances that it calls. If one of
    the arguments
    changed, if the control is gone, or if recovery could not restore a value
    that the press needs (CLIENT-144), nothing is sent, and the page says that
    it changed.
  - _A repeated press._ A press on the same control with the same arguments as
    the one that it waits for ends without a message if it is not sent. It also
    ends if the earlier one was refused.
  - The event has the number of the gesture, so a press that waits keeps its
    identifier. A press that waits ends with its view, and with the page.

### The sign on a pressed control

The host marks the control of a gesture that has no answer 150 ms after the
person made it. That includes a gesture that waits in the page, for the answer
to typed text (CLIENT-65), for the answer to an earlier press (CLIENT-141), or
behind another gesture, and has no event yet. The
control pulses, or fades under the reduced motion preference, and gets
`aria-busy`. A form's gesture marks the button or the field that submitted it.
The control gets no mark if the core's reply to the gesture contained a change
of the page, if the page shows the gesture's pending display value, if its
template sets `aria-busy`, or if the component already shows the change, as a
text field and a set of tabs do. The mark ends with a reply of the core that
changes the page, the start of the pending display, the outcome of the event,
the end of a gesture that made no event, a refusal by the page or the core, or
the end of the view. A busy reply and a lost connection keep the mark of an
event, because it is still open. A reviewed control gets it only from its own
event, after a separate confirmation if it needs one. The mark says that a
gesture has no answer yet and nothing about its result, so CLIENT-51 holds.

### Pending display values

An ordinary template can supply [pending display
values](../../common/patterns/compiled.md#show-a-pending-action) for a
submission that needs the server. The host selects only the strings already
supplied by the template and its checked holes. The scope is the mounted
pattern, excluding nested pattern slots. A literal `data-pending-scope="item"`
on a control and output narrows the match to the same innermost list item.
A scope that is computed, unknown or lacks its item matches nothing.
A preview can replace ordinary text
and the declared pressed states. It cannot affect a trusted surface, event
arguments, editor contents, or the state used to run a subsequent handler.
After any required confirmation the host may show the preview as soon as it
posts the gesture to the worker. The preview has the values that the view shows
at that moment, after the effects of the person's earlier gestures that the
core has applied. A gesture that was confirmed separately keeps the values of
the moment of the gesture, and gets no preview if they have changed since. A
gesture whose preview has not started has the ordinary sign, also while it
waits for the core's first frame (CLIENT-59). The sign does not come back if
the preview is removed before the outcome of the event. If the worker returns no event, the host
removes the preview. A second gesture conflicts with a pending preview only
once it has an event ID. A busy reply keeps the submission pending. Settlement,
unmount, or session interruption removes the preview. Ordinary handler
prediction and dependency tracking still follow CLIENT-42 through CLIENT-51.

### A shared editor

- **CLIENT-81.** An editor bound to a text field (DATA-81) keeps its
  document in the component (CLIENT-11). A person's change is applied in
  the editor at once and sent as an edit event stated against the last
  version the client has confirmed. Edits made while one is unconfirmed
  are sent together in the next event. An unconfirmed edit is a pending
  event like any other (CLIENT-42 to CLIENT-51): it is shown, it is
  confirmed or refused by the server's outcome, and it is never dropped
  without a report. An editor addresses its text as a press addresses its
  handler: by the space and the instance that the core gives for the template
  on the page, the nested patterns around the template (a template, a row and
  a slot for each), the plan, the view, the template, its row and the hole,
  and by a number that the client gives to each editor on its page. So each
  editor reaches its own field, in a conditional part, in each item of a
  list, and in each place where the page shows an instance (CLIENT-41). The
  server serves an address under the checks of the instance that it names.
  An editor that gets no text from the server shows the text that its host
  passes, is read-only, and says one of these reasons:
  - The text is not shown to this person, or it does not exist. The client
    cannot tell which.
  - The page has changed and does not have the editor any more.
  - The server cannot follow the path to the editor, or the page shows
    a branch or an earlier state.
  - The session has 1,024 editors of the space open. The editor keeps the text that the
    server sent last, and says that it shows no later changes.
  - The server cannot open the text now.

  When the part of
  the page with an editor closes, the client still sends what the person
  typed there. It shows a report with the text if the server refuses it.

  The same holds when the whole page goes:
  - A page that an application shows in an element of its own document
    leaves the element at once, and keeps its session until the server has
    the text, for at most ten seconds and for at most four such pages of a
    document.
  - The shell holds a link, also to another site, an address that a pattern
    opens and a reload that the page starts, until the server has the text.
    It holds them for at most five seconds, and not without a connection.
    After 300 milliseconds it says that it saves the text. When the person
    asks for a page again, it goes at once. When a text was not saved, the
    shell stays on the page, which shows that text, and says so. A browser
    does not let a page hold Back, Forward, its reload button or its address
    bar.
  - What is still unsaved stays in the browser tab (CONN-22). The next page
    of the same person that shows an instance of the space sends it to the
    field where it was typed, under the identifiers of its events, so it is
    stored once. An edit in a nested pattern waits for the instance that
    contains the path to its editor. The shell's own pages, such as Members,
    do not send it. The server checks it as an ordinary edit. When the
    server refuses it, the page shows the person the text. The page shows the
    text and does not send it when the space was restored from a backup, or
    when the text is older than a day, for which a server recognizes a
    repeated event.
  - The browser asks the person whether to leave when the shell cannot tell
    that the next page sends the text: when the tab closes, goes to another
    site or has no room for the text, for the browser's own reload button and
    address bar, and in a browser that does not tell a page about
    navigations. The shell asks also on a later page, as long as the tab has
    a text whose space was not opened again.
  - When the person may not see the page any more, or the tab has no room for
    the text of a view that closes, it shows the text that was not saved. A
    document shows such a text only while the person who typed it is the last
    who opened a view in it.
- **CLIENT-82.** A client that has an editor on a text field is sent that
  field's changes as edits with their versions and committed `span_token`
  slice coordinates, and not as the whole text
  (including any `DATA-82` slice relocation `(old_child_start,
  new_child_start, len)` when a parent `span_token` commits after one or
  more anchored orphan children, together with translated `DATA-84` range
  offsets under CLIENT-83, and on a reconnect or `CONN-18` resync `first`
  the committed `span_token` slice coordinate map since the subscription's
  prior position or `HistoryUnavailable`, VIEW-93). The editor maps them
  over its own unconfirmed edits, by the mapping of DATA-82, which the core
  in the browser supplies. Every other reader of the field is sent its
  value.
  While a person composes text, the editor holds these edits and applies them
  in order when the composition ends. The rest of the page goes on. A
  composition also ends for the editor when its field loses the focus, becomes
  disabled or read-only, or closes, and when more than 256 changes or
  more text than one field can hold are waiting. After a reconnect the editor
  resumes from the last version that it holds.
- **CLIENT-83.** An editor draws a highlight for each range its host
  passes, between the offsets the core gives for the range's anchors,
  mapped over the editor's unconfirmed edits. It never decides where an
  anchor is and never writes one. Elements the host places beside the text
  name a range and are laid out beside its first line.
- **CLIENT-84.** A selection event from an editor carries its offsets, the
  version they are stated against, and whether unconfirmed edits lie
  before them. A handler makes anchors from it (DATA-85).
- **CLIENT-85.** Carets and selections in a text field are presence. Every
  text field has a room of its own (CLIENT-94), which no pattern declares and
  no pattern's code reads. An editor bound to the field is what uses it: the
  editor publishes its focus and its selection as the session's value, and
  draws the entries of the others. The room's messages, its bounds, and the
  removal of an entry are those of every room (CLIENT-94 to CLIENT-97). Its
  policy is the text field's. A session that may read the field is sent the
  carets (LABEL-95), and a session publishes one where an edit of the field by
  its principal would be admitted (LABEL-106), so a reader with the editor
  open is shown who edits and shows no caret of its own. The server states
  each entry's principal, and no client names itself. The editor's element may
  be passed a collection of profile records
  ([LANG-135](02-pattern-language.md)). It labels a caret with the
  `displayName` of the record whose `principal` is the entry's, and draws the
  caret with no name where there is none. It colors a caret by the entry's
  number, which is the same for every viewer of the room. A text field's room
  adds one rule. A selection is stated against a version of the field, is
  shown when the receiver reaches that version, and is discarded when the
  receiver has passed it without the edits to map it. A failure of presence
  clears carets and never makes the editor read-only.

### Presence

Presence is for what sessions show each other while something is
happening: a pointer on a canvas, an item being dragged, who has a list
open. It is fast, it has no history, and each session owns what it shows.
A pattern declares it as a field ([LANG-130](02-pattern-language.md)), and
a [guest frame](#guest-frames) reads and writes the same rooms.

- **CLIENT-94.** A _room_ is named by a presence field and the instance or the
  row that owns it. A session is in a room while it holds a subscription whose
  view reads the field or its entries, for that instance or for a row in the
  subscription's window, and while it may read the field (LABEL-106). The
  server derives this from the subscription and the plan, and no message joins
  or leaves a room. A subscription with the flag `held` puts its session in
  no room (REPLICA-24). A session in a room has at most one _entry_ there, however
  many of its views read the room. It has one while its value of the field is
  not `undefined`, which a default makes true from the start. The server host
  gives an entry a number when it is first published, unique in the room for
  as long as the host holds the room, and states with it the session's
  principal ([CONN-9](17-connection-and-compatibility.md#opening-a-session)).
  Two sessions of one principal have two entries. An entry names no session:
  its number means nothing outside its room. An entry lasts until its
  session clears it or leaves the room, and no time removes one: a mark
  such as "is typing" is cleared by an event of the pattern.
- **CLIENT-95.** A write of a presence field is applied in the client at once.
  Where the handler that wrote it writes only presence and session-scope
  fields, the client then publishes the value in a `present` message, and
  nothing else is sent (CLIENT-52). The client publishes a room's value at
  most once for each animation frame and at most at the rate `welcome` states.
  It always publishes the latest value, so a value that was replaced between
  two publications is never sent. Where the handler also writes a stored
  field, the presence write is part of the event's prediction: the client
  shows it at once, publishes it when the event commits, and undoes it when
  the event is refused (CLIENT-54). The other sessions therefore see a drag
  end after the row it moved has its final position, and never before. The
  server discards a presence write in a handler it runs. A write of a value
  whose encoding is larger than the bound `welcome` states for presence fails
  in the client, as a write over the largest value fails
  ([CALL-30](20-invocation-and-outcomes.md#what-an-outcome-holds)). When a
  session leaves a room, by unsubscribing, by moving its window, or by ending,
  its entry is removed for the others. Its value stays in its client and is
  published again when it is in the room again.
- **CLIENT-96.** The server sends a session the entries of each room it is in,
  in `presence` messages: every entry after the `first` of the subscription
  that put it in the room, and each change after that. A message states
  entries and not a history: the latest value of each entry that changed since
  the last message to that session, and each entry that was removed. A removal
  is always sent. A `presence` message has no sequence number of CLIENT-14,
  and a client that subscribes again is sent its rooms whole. The client holds
  the entries in the core, as rows of a relation that it never sends and never
  stores, and the last stage of a view reads them (CLIENT-55). The session's
  own entry is the client's own value, marked `own`, and waits for no message.
  A reference to a row in an entry's value is a reference like any other: it
  grants nothing, and the receiver reads through it as itself (DATA-10). While
  a client has no connection, each room holds its own entry alone.
- **CLIENT-97.** Presence never delays a stored write and never fails one. A
  `present` message is not an event: it has no client event identifier, no
  outcome, and no retry, and it enters no queue of a space. A room that the
  server cannot serve, a `presence` message lost with its connection, a
  publication over a bound, and a session that the server tells its entry is
  not relayed each change what the others are shown and nothing else. Every
  view still shows its stored rows, every event still commits, and an editor
  still edits (CLIENT-85). After a plan upgrade that changes a presence
  field's type, the server empties the field's rooms, and each client
  publishes again under the new plan (CLIENT-26).

### Session-scope rows

Session-scope rows are held by the client and are never written to the
server's durable store (DATA-24).

- **CLIENT-52.** A handler that writes only session-scope rows runs on the
  client, and its result is final there. Nothing is sent. Where a handler
  runs follows from the scopes of the rows it writes and from nothing
  else: a bound handler that the pattern does not return is sent as a
  verb is when it writes a row of another scope.
- **CLIENT-53.** A handler that reads session-scope rows and writes rows of
  another scope runs on the client as a prediction and on the server for the
  commit. The plan lists the session-scope fields the handler reads, and the
  `event` message carries the values that they had before the handler ran. It
  also carries each session-scope list that the handler can read or that has a
  row which one of these values names. It states every row of the list in order,
  with the fields that the handler reads, and it states a list without rows too.
  On the server these are inputs of the event, with the label of a value the
  acting principal supplied, and the rows of a list exist for this run alone.
  The message has no labels, so the client leaves out a whole list if not
  everybody may read each part of it that the message would state. The server
  refuses an event as `invalid` if its handler read a session-scope field or
  list that the message does not carry, or if it would store a reference to a
  session-scope row. The values can name a stored row that this session was
  never sent, because the tab kept them from an earlier session. The handler
  finds such a row only if the acting principal may read it. The values are
  bounded in bytes. An event over the bound is
  refused as `budget` with the bound `event-bytes` (CALL-29).

  The same holds for a verb of another instance that the handler calls: a call
  runs in the session of the event that causes it, so the verb reads the
  session-scope values that its instance has in that tab. An event can have
  several calls, and a called verb can call another one. Each reads what the
  earlier runs of the event left in the tab. The message names the
  session-scope fields and lists that the tab has changed in other instances
  and that an exported verb of their instance can read. A field that it does
  not name has the value that the server holds for the tab, or its default. A
  list that it does not name is empty. To find the called instances, the
  browser runs the handler itself. The message has the values of the instances
  that this run called. It has the changed values of all other instances if
  the browser cannot run the handler, if the run read a value that the space
  stores, which the browser can lack, or if a called instance can pass the
  call on to another one. The limit for all these values is 65,536 bytes. The
  server keeps them with the event in its log. The message names a field
  without its value, or a list without its rows, in these cases:
  - The value or the rows do not fit.
  - The server could not restore the confidentiality of the value from the
    declaration of the field.
  - Not everybody may read each part of the list that the message would state,
    or what decided its rows.
  - The browser's run did not call the instance. The server's run can still
    do so, for example if somebody has changed the reference.
  - A called verb had left the value or the rows in an instance that the page
    has not shown. The browser cannot send them before it has the plan of that
    instance. The server holds the fields for as long as the session lasts, so
    this concerns a field only once the tab continues with a new session
    (CLIENT-7).
  - The value or the rows do not fit the current plan of the instance, and the
    browser does not have that plan yet. A value whose field that plan no
    longer has is left out instead.

  If a called verb reads such a field or list, the server refuses the event as
  unavailable. It does not read another value instead, since the tab holds one
  that it does not know.

  The message also names the fields that called verbs have written in this tab
  in each instance of the space, and the fields of each list that one has
  changed. The caller can have taken what it sent from data that the space
  stores. If the event's handler or a verb that it calls sends to another space,
  the server labels what it sends accordingly (XSPACE-68).

  Until an event has its answer, the browser does not know what the verbs that
  it called left in the tab. A new event is open in a field or list if both of
  these hold:
  - The earlier event called an instance whose exported verbs can change a
    session-scope field or list. The browser cannot tell which instances an
    event called if its own run read a stored value, such as the reference that
    names the instance. It then counts every instance of the space that the tab
    shows. The same holds for an earlier event of the instance itself whose
    handler can change the field or list, if the browser could not run it to its
    end.
  - The new event can read the same field or list, because it calls that
    instance too or runs a handler of it. Nothing that the person or a later
    event did in the tab has given it a known value since.

  If the server offers `unanswered-events` (CONN-5), the new event goes out at
  once. After its values it names each such earlier event, in order, with the
  open fields and lists. It also carries the values that the tab has now. The
  server runs the events of a session in their order, so the earlier one has
  ended by then. Before the server logs the new event, it puts in what the
  earlier ones left in the open fields and lists. The event is then the same as
  if the browser had sent it after the answers, with the labels of the values,
  and a replay reads nothing else. The server uses what it keeps for CLIENT-144
  and applies the same checks:
  - Only an event of the same person, signing key and space counts, and only
    what this session may see.
  - An earlier event that was refused left nothing. The values that the new event
    carries stay.
  - If the server does not have what an earlier event left, it does not run the
    new event. This is so after a restart, and while the earlier event still
    waits for another space. The same applies if it kept nothing because no
    handler that ran for the earlier event can change a value of the tab. It
    answers `rejected` with the reason `dependency` and keeps no outcome. The
    browser takes this answer as a question. It keeps the event pending and
    waits for the outstanding answers. Then it sends the event again with the
    same identifier. This message names no other event, and the answer to it is
    final. If no page is left that holds the values, the first answer is final
    too, and the change does not happen. This is the case after a reload and when
    the view was closed.

  An event that the browser sends again states the open fields and lists as the
  answers left them. An answer that comes without what its event left, for
  example because the server restarted in between, does not say that the event
  left nothing. The browser then states the open fields and lists of that event
  as unavailable, and so it does if the view of the earlier event was closed
  before its answer. A verb that reads one of them is refused as unavailable.
  An event that the browser gave up, because one that it depends on was refused,
  left nothing.

  The browser sends no second copy of an event that names others while the first
  has no answer on the connection. If a new connection reaches a server that does
  not offer `unanswered-events`, the browser does not send such an event as it
  is. It waits for the outstanding answers and sends the event with its values.

  A new gesture waits in the core for the answer, as CLIENT-141 says, in these
  cases:
  - The server does not offer `unanswered-events`.
  - The open field or list belongs to the instance of the new event.
  - The tab itself has changed the open list in the earlier event or after it.
    Only with the answer does the browser know which rows the list then has.
  - The earlier event ran with another version of the pattern.

  A called verb that changes only stored rows opens nothing.
  An event with no tab behind it, such as one from a rule or from `cf call`,
  reads the defaults, and what it writes to session-scope rows ends with it. A
  press that calls a verb in another space belongs to its tab in the same way,
  but the values of the tab do not travel with that call yet. The message
  carries values of other instances than its own only if the server offers
  `called-values` (CONN-5). In a session without this feature, the server cannot
  know what the tab has changed. It then refuses the event as unavailable if a
  called verb reads a field or a list of an instance that the browser draws.
  An event that waits for its answer and names no other event is sent again with
  the same bytes. If the tab then reaches a server that does not offer
  `called-values`, that server refuses an event with such values as invalid. The
  change does not happen, the page says that the action could not be completed,
  and a new press goes without the values.
- **CLIENT-140.** With the feature `event-provenance` (CONN-5), an `event`
  states where the control was and where its values are from. The place is the
  subscription, the template with its nested patterns and its row, the number of
  the event binding, and the number of the delivery that the page showed. For
  each argument and each session-scope value, the client states:
  - The limits: the confidentiality of everything from which the value was
    made, as the client received it. The text of a text field has the limits of
    every value that the field was given since it was created. Another value
    that a component sends has the limits of everything that its element shows.
  - Whether the person entered every part of the value. A pasted text and a
    chosen file count as entered.
  - The column of the control's row, if the value is an unchanged copy of it.

  The rows of a session-scope list have no such statement. They have no limits,
  because the client leaves out a list that not everybody may read (CLIENT-53).

  The client also states the limits of the row and of the conditions around the
  control, because they limit the fact that the event happened. A `subscribe`
  that returns session-scope values to the server states the same for them. The
  number of the delivery is valid on its connection only. A client that sends
  the event again on another one leaves the number out. The server checks
  the stated place against the evidence of a press and resolves each applied
  pattern in the view of the person who pressed. The limits and provenance
  are claims of the client. A person
  who states fewer limits gains only what they could do by typing the value
  themselves.
- **CLIENT-54.** A session-scope write by such a handler, such as clearing a
  draft after a send, belongs to the client. The server does not store it.
  The client makes it final when the event commits and undoes it when the
  event is refused, so a refused send returns the draft. If the person has
  changed the same field since, the later change stays. A component that keeps
  its draft itself, such as `cf-message-input`, follows the same rule and shows
  a returned draft beside the later text. It gets the draft back also when the
  client refuses the press before it makes an event. A draft whose component
  has left the page by then is lost. A client can lack
  stored rows that the handler reads, and its own run could then write
  another value or none. The committed outcome therefore comes with the
  values that the server's run wrote to session-scope fields, and the client
  makes those final in place of its own. This also holds for a handler that
  the client may predict, since the server does not know which rows the
  client had. The values come with the outcome also when the rows of the page
  follow later because another space is in use. A value carries the
  confidentiality that it has on the server and no integrity, since the
  client cannot vouch for it in a later event. The client's own run stays
  in force where nothing is returned, and for changes to a session-scope list
  if the session does not name the feature of CLIENT-143. A client that lacks a
  stored field which the handler writes runs it only once the event has
  committed, and drops that run if it read anything that the space stores.
  Nothing is returned in these cases:
  - The person may not read one of the values on this page.
  - The label of the instance can hide the outcome (CALL-16).
  - A later event could not restore the confidentiality of one of the values
    from the declaration of its field, or one of the values is a pattern
    reference, or names a row of a session-scope list whose changes are not
    returned. To a session that names the feature of CLIENT-143, the outcome
    returns the other values. It names this field, and the client keeps what its
    own run left there. Only a session that may read the value gets this
    outcome.
  - The handler belongs to a parent pattern and an embedded child calls it.
  - The event is on a branch.
  - The outcome reaches the client without the deltas of its frame, or from
    the receipt of an earlier run. CLIENT-144 has an exception.

  A session-scope write by a called verb belongs to the tab in the same way,
  whether the handler of the page or another verb called it. The server's run
  of the verb decides the value, since the browser can lack the rows and the
  plan of the called instance. The outcome comes with one result for each
  instance that has changes, and names the instance. The result for the event's
  own instance names it too if a called verb changed the tab there. A result has the fields,
  and the steps of CLIENT-143 for the lists. If a handler calls an instance
  more than once, or a verb calls back into the instance of the event, the
  result has what all these runs left, and the later write of a field counts.
  If the result would have to leave out a list that a called verb changed, or
  a field of the page's own instance that it wrote, the server refuses the
  event as unavailable, because the tab would go on with other values. The
  browser core of a tab holds the session-scope values of every instance, by
  space, instance and plan, also of an instance that no page of the tab shows.
  Every view of the instance in the tab shows the value, including a view that
  opens later, no other tab does, and a refused event changes nothing. If the
  event also calls other spaces, the values wait for their answers with the other
  changes to the tab (XSPACE-67). The
  server keeps the session-scope fields of an instance that it draws inside a
  page, or that a page calls, in memory for as long as the session lasts. It
  keeps no list, only the names of the lists and fields that called verbs have
  changed. It drops what a call writes when no tab is behind it. It
  sends these values only to a session that understands `called-values`. In
  any other tab the event commits, and the fields and lists of another
  instance stay as they are there. A later event whose verb reads such a list is
  refused as unavailable, because the server knows that the tab lacks its rows.
  If a called verb changes a session-scope value of the event's own instance,
  the server refuses the event of such a tab as unavailable. The tab could not
  say later that the value can hold stored data (XSPACE-68).

  A value of the client's own run can name a row that this run created. It
  becomes the server's row if two conditions hold. Every run of the event on
  the client created the same rows with the same content, and the server's run
  created rows at the same sites and ordinals and at no others. Otherwise a
  site and an ordinal can stand for another row than the one the person saw,
  and the client forgets each value that names a row of the event. An entry of
  a list goes, an optional field becomes absent, and a field with a default
  gets the default. Any other field keeps the value from before the event. The
  other session-scope writes of the event stay. A later event that names such
  a row is not run on the client, and the server decides about it (CLIENT-46).
  The client does not compare the content with the server's, since it seldom
  holds the rows. The server's row at that place can therefore have another
  content, if the handler read a stored row that the client lacks or drew a
  random number.
- **CLIENT-143.** To a session that names the feature `tab-list-changes`, the
  committed outcome of CLIENT-54 also states what the server's run changed in
  the session-scope lists that the handler can write. For each list these are
  the steps in their order. A step creates a row, sets values of a row, moves it
  behind another one or removes it. The client applies them in place of what its
  own run did to this list, so that its rows are the ones that the server knows.
  If its own run created the same row, the client keeps the identifier that the
  row has on the page. It is the same row if both runs created it in the same
  place (CLIENT-46). The outcome states no place for a row that a loop created,
  nor to a session with limits, because a place tells what the handler branched
  on. The site, ordinal and returned values have to agree then. If a value
  is withheld, both runs must also create the same number of rows at that
  site in this list.
  A value that a later event could not restore the confidentiality of stays on
  the server. The step says that there is one, and the client keeps the value
  that its own run gave the row or that the row has. The value is unavailable
  if the client has none. If the declaration of the list does not add the
  confidentiality of what decided a step, the outcome says only that the list
  has changes which the tab does not learn, and the client keeps what its own
  run did. The same holds for another list with rows from the same site, because
  the ordinals count the rows of both. Only a session that may know what decided
  a change gets such a note, and the note does not state the confidentiality. An
  outcome whose changes exceed a budget of 262,144 bytes states no lists,
  and the client keeps what its own run did. The server applies this limit
  twice. While collecting the changes it counts 36 bytes per step plus the
  memory allocated for its values. Before returning them it counts the packed
  lists, including labels, row references and positions, plus the encoded
  labels of withheld lists and values. For each atom that the server can
  redact it counts the larger of the stated and redacted sizes (CLIENT-89).
  If it cannot pack the changes, it states no lists.
- **CLIENT-144.** A connection can end between the commit of an event and its
  answer. The server therefore keeps in memory for a while what CLIENT-54
  returns, with no copy in the store of the space (DATA-24). It gives this only
  to a session with the signing key of the one that sent the event, when that
  session asks for the outcome of the same event (CALL-18) and shows its
  instance. The session must also learn as much of the lists of its tab as the
  first one (CLIENT-143). The values then come in a frame together with the
  outcome, before the answer to the question, and the client applies them as it
  does with the first answer. The server checks what the session may read when it
  sends the values. A right that the person lost meanwhile withholds them like
  any other value of CLIENT-54. The server keeps the values for ten minutes at
  most, up to 1 MiB for each signing key and 16 MiB in all. It counts the
  packed changes, the labels kept on the server and the entry itself.
  For a call into another space these limits apply from the time the call
  starts. The values are available for recovery only after a visible commit.
  A view that stays open gets its live answer even if the server has dropped
  the recovery copy. The server drops the oldest entries first, and a restart
  drops all of them. If a client had to ask for the outcome, gets it without
  the values, and cannot tell itself what the event changed in the tab, it
  keeps what the tab contains. This includes a press that read the clock or a handler that can
  draw random numbers, since the server supplies those values. The client says
  that the action was saved and that the page did not learn what it changed
  there, so the person does not repeat it. A client
  asks only after it subscribed again.
- **CLIENT-55.** The last stage of a view, which reads session-scope rows, is
  evaluated by the core in the browser. A value that stage computes for a
  hole whose sink class is not plain display is checked by the kernel in the
  browser against that sink class before the host receives it.
- **CLIENT-142.** The server computes a view without the rows of a session-scope
  list, because it does not hold them. The client computes a query itself if
  all its inputs are session-scope relations, bound fields, the viewer or the
  time. If a query reads such a list and other rows as well, the client
  evaluates it without the relations that it does not hold. An expression that
  needs one of these relations fails by itself, also if it asks whether the
  value is available. The client replaces the server's value of each expression
  that succeeds this way and that fails without the lists, and the new value
  also takes the labels of what decided that the query has a result. Every other
  expression keeps the server's value. This does not reach rows that the server
  computed for another list, nor a list that an embedded pattern gets as an
  input, so an expression there finds the session-scope list empty.
- **CLIENT-56.** A rule cannot read session-scope rows, and a plan in which
  one does is rejected.

### Proposed lifetime of a model control in one tab

In the [one-tab proposal](../../plans/session-model-requests.md), the
browser core owns a slot for the mounted occurrence of the control. Its
identity includes the authenticated session, principal, space, instance,
plan revision, view mount, call site and repeated row occurrence. Reordering
the rows preserves the occurrence. Removing and reinserting a row creates a
new mount. Neither a tab identifier nor a digest of the prompt identifies
a request.

| Event | Effect on the slot |
| --- | --- |
| Open preview | Capture the exact text, model and current authority for confirmation. Start no work. |
| Confirm | Check the preview again. A mismatch requires a new preview. A successful confirmation consumes that preview once and starts one pending generation. |
| Edit after confirmation | Change the next preview's inputs. Leave the pending snapshot intact. |
| Stop | Retire the generation before requesting cancellation. Clear its display and keep the draft. |
| Receive a result or failure | Accept the first terminal event only for the current pending generation with current authority and display access. Show plain text or a local error. |
| Ask again | Start a fresh preview. A confirmation replaces the prior generation, even for identical text. |
| Lose access, disconnect, change plans or unmount | Retire the slot, clear its display and cancel outstanding work. Reconnection and remount start empty. |

A pending control always offers Stop. The client neither infers failure
from elapsed time nor resubmits on an interval. A provider can report a
terminal failure, including exhaustion of its work budget. The core uses a
fresh generation for each confirmation and invalidates the previous one
before dispatch. A completion racing cancellation cannot restore a retired
display.

### The first screen

A first screen is one request and one response, as
[the budgets](01-targets-and-measurement.md#what-the-end-to-end-budgets-leave)
require.

- **CLIENT-57.** The `first` message carries everything the first screen
  needs: every plan the client lacks, with its templates and the handler
  functions the client may predict; the rows of each window; the support
  rows; values from other spaces; and the positions. The client sends
  nothing more before the screen is interactive. The transport counts one
  sequential round trip.
- **CLIENT-58.** A template the client has never received is unseen content,
  and the cold-open target covers delivering it.
- **CLIENT-59.** The `first` message can also carry a change list, in the
  encoding of a frame's, that fills every hole of the first screen. The
  server evaluates the per-user stage, and the session stage with the
  defaults of a new session, to produce it. The list only saves time. The
  server leaves it out if it cannot compute or encode it, and a host that
  cannot decode all of it applies none of it.

  The host can apply the list before the worker has started. When the core
  has installed the plans and the rows, it renders the screen from them and
  takes over. If its render equals the list, its first change list for
  unchanged state is empty. If it differs, its first change list replaces
  the whole screen. Text that a person typed and did not send is then lost,
  as is the focus.

  A gesture on the applied list waits for the core's first change list. If
  that list leaves the screen as it is, the gesture is handled as on any
  screen, and evidence is signed only for values that the control showed
  and a delivery holds. If the list replaces the screen, a reviewed
  gesture is refused with the message that the page changed. Another
  gesture, also an edit of a text field, goes to the element of the new
  screen that has the same template in the same rows. It is refused with
  that message if there is not exactly one, or if its element was in an
  embedded view.

  A text editor on the applied list is read-only. It asks for its address
  and opens its text after the core's first change list. An editor that this
  list removes asks for nothing.
  Gestures on the applied list enter the core in the order in which the
  person made them. A separate confirmation opens when the turn of its
  gesture comes. Later gestures, such as text typed after it, wait until the
  person answers or cancels it, or the connection breaks. Until then a field
  shows the typed text.

  A `subscribe` says whether the client needs this change list. It asks
  only for the first view of a worker that has rendered nothing yet, and
  only where the server confirmed `first-drawing`
  ([CONN-5](17-connection-and-compatibility.md)). A view that a running
  worker adds, and a view that a session gets again, carry rows only.
- **CLIENT-79.** The HTTP response that carries a first screen is issued
  for a session the server has already authenticated, and the request
  names that session. The response states the session's generation and
  positions and its place in the session's sequence of messages
  (CLIENT-14). The identifiers and the label dictionary entries it carries
  are recorded for the session as a `frame`'s are (CLIENT-18, CLIENT-20).
  A `frame` that arrives on the socket before the response is applied
  after it or dropped by its number, so a race between the two never moves
  the client to an earlier state.
- **CLIENT-60.** A value from another space that the first screen shows is
  read with the rows of the first screen as its parameters. Author badges
  for a window of 50 messages are read for the authors of those 50 rows. The
  server reads such values in parallel under a deadline, as
  [Across spaces and servers](12-across-spaces-and-servers.md) describes, and
  each one passes the delivery check of CLIENT-62.
- **CLIENT-61.** Of the 200 ms the cold-open budget leaves, the client's
  share, from the first byte of the response to an interactive screen, is
  proposed as 60 ms at the median and 150 ms at the 95th percentile, measured
  in a browser. Record the combined WebAssembly and client JavaScript sizes
  and the individual sizes of CLIENT-12 with these timings.

Which side does what at open is a measured choice among four options:

| Option | The server at open | The client at open | Cost elsewhere |
| --- | --- | --- | --- |
| Compute on open | Wakes the space, evaluates the first-screen queries through indexes for this viewer, and sends plans and rows | Instantiates templates and fills holes | None. Nothing is stored. |
| Resolved first frame | As above, and also evaluates the per-user and session stages and fills the templates | Displays the frame, then takes over the session stage | The server runs the client's stage once per open |
| Stored first screen | Reads first-screen rows kept per label class | Instantiates templates and fills holes | Maintenance at write or park time, storage, and invalidation |
| Warm ahead | Starts waking the spaces a first screen links to before they are opened | Nothing extra | Work for opens that do not happen |

The starting point is to compute on open and send a resolved first frame, as
CLIENT-59 describes, because it stores nothing and needs no invalidation. A
first screen is stored only where measurement shows that computing it
exceeds the server's share of the budget. Every option keeps the same
bounds: one response, work proportional to the visible window, and no
dependence on history. Sending the first screen as streamed HTML is not the
starting point, because it needs every component to render identically on
the server and in the browser.

### What a client is sent

- **CLIENT-91.** The component library has two controls for a principal,
  and they are the only places where a principal's identifier is text.
  `cf-principal` takes a `Principal` and shows its identifier in the text
  format of [IDENT-1](22-identity-and-delegation.md#principals), with an
  action that copies it. `cf-principal-input` takes text that a person
  types or pastes, and its event carries the `Principal` the host parsed
  from it. It sends no event for text that is not an identifier. The
  first control's hole has the sink class of text and is checked as any
  hole is (CLIENT-62). The principal in the second control's event is an
  argument a client supplied: it proves nothing about the person it
  names (LANG-32), and a handler that addresses or admits someone by it
  checks it as LANG-34 says. No hole and no event gives a pattern's code
  the identifier as a string (LANG-81). The names are placeholders.
- **CLIENT-132.** `cf-url-param` shares one string with a parameter in the
  fragment of the page's URL, the part after the `#`. Its `name` is a
  constant of up to 32 lowercase letters, digits, `-`, and `_` that begins
  with a letter. The shell keeps `panel`, `k`, and every name that begins
  with `cf-`. When the page opens with the parameter and the pattern shows
  another `value`, the host sends the control's `change` event once with the
  text from the URL. The text stays in the URL until `value` changes, so a
  handler that refuses it leaves it there. After that the URL follows
  `value`, with no new entry in the page's history, and an empty `value`
  removes the parameter. Copying the URL therefore copies the state it
  names. Where a control has read the URL, a change of the fragment by the
  person opens the page again.
  - A person can be led to open a link without choosing what it says, so
    the event counts as no gesture. A plan is refused unless the event is
    bound to a handler that runs on the client (CLIENT-52), and such a
    handler writes only session-scope rows. The text is untrusted: the
    handler checks it.
  - The address bar is a display to the viewer, so `value` may hold what
    that viewer may read, a private value included (CLIENT-62). A browser
    sends no fragment to a server. It does keep the URL in its history, and
    a person who copies the URL shares what it holds.
  - Only the root template of the page's own pattern controls the URL. The
    control does nothing in a sub-pattern, in an item of a list, in one arm
    of a conditional, in an instance the page shows inside another, in a
    past version, or in a frame.
- **CLIENT-92.** The file control lets a person pick files. When the
  person picks, the host uploads each file (EFFECT-57) and then sends the
  control's event once, with the name and the blob reference of each
  file that was stored, each with its receipt. The progress of an upload
  is the control's own display and is no state of the pattern. A file
  whose upload is refused is left out, the control shows why, and no
  event is sent where none was stored.
  The control also has a field for the web address of a picture, which the
  server downloads and stores (EFFECT-76). The pattern then receives the
  same event as for one picked file, with a name that says only the type of
  the picture. The host draws the field and sends the address to the server
  itself. A pattern cannot fill the field, read it or submit it: no attribute
  or property names it, and an element around the control receives no event
  that tells what the person types or pastes. The server requests what the
  field holds, so a pattern that could write there could send row data to
  any host. An element that shows a file
  takes a `BlobRef` (LANG-124). The host fetches the bytes (EFFECT-59)
  and gives the element an object location that lasts as long as the
  element. It puts in the page no location that names the bytes or
  holds a token. It shows the bytes only through elements that run no
  script from them, an image, an audio or a video element, and a
  download, and it never navigates to them or places them in a frame.
  No other value names what such an element loads: a source is requested
  as soon as the view is drawn, so an address there could carry row data
  to its host with no act of the person. A space takes no new plan whose
  `src` holds text, and the renderer never writes one. A picture elsewhere
  is shown as an outside link, or stored first by the person who adds its
  address to a file control.
- **CLIENT-145.** For a value the viewer may see, `cf-author` draws only
  the authorship in the integrity label of its bound `$value`. The core
  renders `AuthoredBy` as the sender and `AuthoredFor` as the principal's
  agent ("You" and "Your agent" for the viewer). It renders "Unknown author"
  without either claim and "Multiple authors" for conflicting claims. A
  nickname supplied by the pattern can appear beside the component and has
  no part in its byline.
- **CLIENT-62.** Each value is checked against the sink class of its hole and
  the viewer's clearance on the server, once, before any byte of the response
  is produced. A value that the viewer may not read is withheld from rows,
  support rows, filled holes, diagnostics, and error text. When a component
  property requires public data and the component's presence is public,
  a private value the viewer may read leaves only that property empty.
  Other holes that may show it keep the value. A failed check still refuses
  the release for a guest input or when a private condition or list decides
  whether the component appears (LABEL-30).
  In a view that the page computes (CLIENT-49), the server checks the rows for
  the viewer and the display. The core in the page then checks each value
  against the sink class of its hole, with the same kernel, and leaves out the
  same values.
  A component property that stays in the viewer's page is a display sink,
  whose audience is the viewer (CFC
  section 8.10.6). Every other property takes public data only, except the
  `value` of a text control and the text of an editor. That text carries the
  label of its field (LABEL-95), and the editor's stream (CLIENT-82) sends it
  only to a session that may read it.
  - `cf-input` and `cf-textarea` show a `value` that not everyone may read
    only if it is a `PerUser` or `PerSession` text field, and their one edit
    handler writes the text to that same field and does nothing else.
    Otherwise they stay blank, and so does such a control while its field
    holds no text. A literal for an absent text is not shown. The rest of the
    page stays. The empty value that the server sends for a control with an
    edit handler keeps the label of the text, so that a session with a limit
    on its reads gets the same answer with and without a stored text. If a
    condition chooses the handler, the rule holds for each handler by itself:
    the control shows the text while its handler is one that edits the field.
    When two arms edit different fields, the server checks the field of
    the selected arm before sending the column, even if both fields have
    the same readers.
    The compiler refuses such a control if its `value` is a private field of
    the pattern's state, with or without a literal for an empty one, and none
    of its conditional handlers meets this rule. It accepts a value that it
    cannot trace to one field.
- **CLIENT-63.** A sink check that cannot parse its input refuses. A value
  for a hole that makes the browser load a URL is refused when no URL can be
  read from it.
- **CLIENT-64.** The word "authenticated" is used for a check of a signature
  or a keyed code that a verifier performs. A token the server issues for a
  client to present later is keyed and is verified where it is used.

### Trusted actions

Every client interaction is cryptographically attributable to the session's
signing key ([IDENT-4](22-identity-and-delegation.md#principals), D52), with
no pre-flight nonce round trip and no repeated 1,952-byte ML-DSA-65 public
key on the wire. A reviewed surface is a template hash and an action node
within it, admitted under CLIENT-70. Browser and native renderers read
the same constants from the verified template. The control names its
action with `data-ui-action`. The nearest surface in that template
declares `data-ui-pattern` and the ordered `data-ui-event-integrity`.
The plan hash binds the constants, and the template hash and action node
select the binding. A client never infers either name from the handler or
reads it back from a mutable widget.

The template declares the action's _disclosure set_, which is the bindings a person must
have seen for the action to mean what the surface says, and which handler
arguments are bound to which holes. At commit the core verifies a gesture by
recomputing the disclosure set over the space's memory image, as the owner
has ruled ([Rulings needed](08-labels-and-policy.md#rulings-needed)).

For high-frequency interactions such as typing in a shared document or
dragging a slider, three ways of combining ML-DSA-65 signing with real-time
collaboration were compared against the real-time targets:

| Design | Collaborator latency at 50 ms RTT | SQLite and cross-space safety | Why chosen or not |
| --- | --- | --- | --- |
| Hold micro-frames on the server until the batch signature arrives | Batch window plus one hop (about 250 to 300 ms) | Clean: nothing leaves the session buffer before the signature | Not taken: adds a quarter-second lag to live sliders, scrubbers, and shared typing |
| Commit unsealed micro-frames durably at once and run an undo commit if the signature misses its deadline | One hop in and one hop out (about 65 ms) | Unsafe and expensive: syncs every burst frame or writes unsigned rows to `batch_log`, leaks unverified state to rules, connectors, and other spaces (XSPACE-12), and lets an unsealed write force cascading rollbacks of other members' commits | Not taken |
| Speculative live overlay with bounded revert ("first-immediate, speculative-live, revert-or-seal") | Zero batch delay on the first edit from idle; about 65 ms (12 ms on loopback) for burst edits via `provisional` deltas from `live_root` | Clean: durable commits, rules, outbox requests, cross-space heads, and trusted surfaces (CLIENT-51) read `confirmed_rows` / `durable_root` only; one seal syncs the whole burst (STORE-80), and a missing signature drops the overlay in memory and reverts collaborators' screens at the deadline | Chosen (CLIENT-113 to CLIENT-116) |

- **CLIENT-112.** Every discrete `event` message (and every installing
  `save`, LIFE-66) carries an inline 3,309-byte ML-DSA-65 signature by the
  session's signing key, referencing `session_slot` (`CONN-26`,
  [IDENT-1](22-identity-and-delegation.md#principals)) so the 1,952-byte
  public key is never repeated per message. The signature covers the
  `Sig_structure` that IDENT-1 gives a key-indexed session signature, and
  the statement below is its payload. An ordinary event signs
  `"cf-event-v2\0"` (an event from a guest frame signs
  `"cf-guest-event-v2\0"` with the frame's cumulative taint label,
  LABEL-107) over `session_anchor` (CONN-26), the 32-byte `space_digest`
  ([SPACE-1](21-spaces-and-membership.md#what-a-space-is)) and optional
  branch identifier, the canonical `abi`-encoded `target` (instance, operation
  number and target tag), the 32-byte `plan_hash`, `client_event_id`,
  `be64(event_seq)`, `be64(created_at_ms)`, the optional `abi`-encoded
  `after_burst_id` ordering predecessor and `sealed_burst` descriptor
  (CLIENT-115, CLIENT-116), and the SHA-256 digest of the canonical
  `abi`-encoded `(arguments, dependencies, session_scope_values)`. An event
  that states where its values are from (CLIENT-140) also signs that statement,
  as the last part of the same digest.
  Within the signed target a handler has tag 0 without an owning row or
  tag 1 followed by its owning row. An explicit call to an exported verb
  has tag 2 without an owning row or tag 3 followed by its owning row.
  Both forms carry authority tag 4 on the wire and neither follows nor
  seals a burst. The server looks up the verb by its export ID
  even when the caller has mounted a handler with the same number.
  An installing `save` signs `"cf-save-v2\0"` over `session_anchor`,
  `space_digest` (and optional branch), `client_event_id`,
  `be64(event_seq)`, `be64(created_at_ms)`, `SHA256(abi(bundle,
  compile_options))`, and `abi(expected_plan_hash, condition)`. On arrival
  the server verifies the signature and `session_anchor` first; if
  `(principal, target, client_event_id)` already matches a recorded or
  admitted event (STORE-15), it returns that event's outcome without
  consuming a new `event_seq` (so a redelivery or a `busy` retry on the
  same session needs no re-signing, CLIENT-24). For a new event, the server
  requires `event_seq` to be unused in the session's monotonic sequence
  window for that space (a `busy` or `rejected` response before admission
  leaves `event_seq` unused for retry, while an admitted event consumes
  `event_seq` whether it commits or refuses). Across a reconnection to a
  new session (`CONN-15`, `CONN-16`), an unsettled ordinary event or
  installing `save` retains its complete logical invocation and
  `sent_generation` (CALL-10), checks `outcome` first whenever needed to
  exclude an unjournaled restore gap, and when safe to replay is re-signed
  under the new `session_anchor` and fresh `event_seq`; for an uncertain reviewed
  action (CLIENT-65), the client first queries `outcome` (CALL-18, waiting
  if `Admitted`, applying if `Settled` including after a `SERVER-49`
  restore, moving to `Unknowable` if trimmed or across an unjournaled
  restore gap, and prompting for a fresh gesture only when `NotRecorded`
  proves it never ran) and never re-signs gesture
  evidence without a fresh gesture by the person.
- **CLIENT-65.** The shell produces evidence on activation of a control
  drawn from a verified template or on a separate confirmation (CLIENT-90).
  A press names the subscription and view that drew the control. Within that
  instance, it names the template, row and slot of each applied pattern from
  the root to the control, including a pattern passed as a value.
  The browser cancels a direct pointer or Space press when the mounted
  control, owning row or disclosed slice (values, labels and provenance)
  changes between press and activation, even if the original value
  returns. Unrelated deliveries leave the press valid. On reconnect,
  the browser refuses direct activations until the subscription has
  a confirmed view on the new connection.
  A held press or an open confirmation stays valid if the new delivery
  discloses the same slice for the same control and owning row. Its evidence
  names the delivery on the new connection.
  A disclosed text field, text area or native `select` shows what the person
  entered, so that is part of the slice, also while the server has yet to
  confirm it. The text of the activated control itself is an input of the
  action, and not part of the slice unless an unreviewed handler also receives
  its edits.
  An activation discloses the slice that the page showed at that moment,
  whatever the person types next. If the newest delivery holds other values,
  the activation waits in the browser while an event of the page is unanswered,
  unless a disclosed field shows a text that no answer can confirm any longer.
  An activation also waits for the answer to an unanswered one of the same
  control that the person made directly before it, with the same slice and the
  same input. Later gestures of the page wait behind it, except the edits of a
  shared text. The page shows no result of an activation that waits, because
  closing the page would lose it. As soon as a delivery holds the disclosed
  values, the shell signs the evidence from that delivery. If the wait ends
  without such a delivery, or if the connection breaks first, the activation is
  refused: nothing is sent, and no confirmation surface opens. A disclosed
  field then shows what the core made of the person's entry, so that another
  activation can succeed. It keeps a text that the server refused. If an event
  committed at positions that the view has not reached, its rows can still
  come, and the field keeps the text at the first refusal, unless the core gave
  the field an older text before. The view removes its refusal message when the
  person dismisses it, when a later action commits or when a new press begins.
  It removes the message before checking visibility for that same press. A repeated activation ends without a
  message if that answer commits or refuses the first one, and the control is
  then gone or discloses something else. After any other answer it is refused.
  A direct activation gives evidence only of what the person could see, so the
  browser tests the page when a pointer or a key goes down, and at a click
  without either, as a screen reader sends it. The drawn text of the pressed
  control and each disclosed value has to be legible (at least 8 pixels high,
  and at least 40% of its color not lost to transparency or to what lies over
  it), neither mirrored nor upside down, and not cut off. All of this is judged
  as `transform` draws it, so a turned or scaled page is no obstacle. The pulse of a control that waits for the server does
  not count as a loss of color. The control has to be in the window. If it is
  only scrolled away, the page scrolls to it and asks for another press. A
  disclosed value outside of the control may be scrolled away. A change of a
  disclosed value while the pointer or the key is down cancels the press. If a
  value from the core replaces what the person entered into a disclosed field,
  that is a change too. A value that waits (CLIENT-11) is a change once the
  field shows it. Other text and other rows may change at any time. The message
  says which of these happened. A control or a value that has just appeared or
  changed needs no wait before a press. Text in the color of its background is
  not recognized. If the pattern's label of a control leaves out a disclosed
  value that the control shows, the renderer adds the value to the accessible
  description.
  The evidence is signed
  in zero extra round trips with the session's signing key
  (`"cf-gesture-v2\0"`). The signature covers every field of CLIENT-112
  together with the template hash, the action node and its target path, the
  session's handles for the instance and the owning row the action belongs
  to, the durable positions `rendered_positions` and the session delivery
  sequence `be64(render_seq)` (the CLIENT-14 sequence number of the `first`
  or `frame` that delivered that subscription's confirmed state to this
  session) the surface was drawn at, `snapshot_digest` over the canonical
  labeled render slice of that action (each disclosed binding's value, its
  kernel label record, and the component provenance at
  `rendered_positions`), the canonical value digest `discloses_digest` of
  the action's declared `discloses` bindings, the digest of the values
  the person entered, and the ordered list of space acts on the pressed
  control. Each act names the space, the verb and the exact terms (SPACE-25).
  The server compares this list with the control it delivered, including
  when the list is empty. No server-issued pre-flight nonce is requested or
  waited for.
- **CLIENT-80.** The server verifies that the signed handles for the
  instance and the owning row belong to the identifiers delivered to this
  session (CLIENT-18) and equal the event's target, and takes the instance
  and the owning row from those verified signed fields alone. Two items of
  a list that show the same values share a plan, a template, and an action
  node, and evidence of a gesture on one does not authorize the action on
  the other.
- **CLIENT-90.** The shell signs the gesture evidence of CLIENT-65 when the
  person activates the element that the host drew from the template
  (CLIENT-31), or confirms on the shell's confirmation surface (CLIENT-73), on
  a browser event marked trusted (`event.isTrusted`), and sends one `event`
  message. CLIENT-65 says when the signature waits for a delivery. A session
  with an `acts-for` link (IDENT-15), code of a pattern, and a guest frame
  never produce gesture evidence, and gesture evidence presented on an
  `acts-for` session is refused.
- **CLIENT-66.** The server verifies the signature and each covered field
  against the session's authenticated key and `session_anchor`. It does not
  construct evidence, and no field has a default. A reviewed action with no
  gesture evidence is refused (LABEL-25).
- **CLIENT-67.** The server builds the action's arguments from the template's
  declared bindings and its own rows in the memory image for the signed
  instance and owning row (CLIENT-80). It accepts a client's value only for
  a hole the template declares as a person's input, checked against the
  signed person-input digest, and reads no row binding from the event's
  untrusted payload. The event also carries the value that the page had for
  each other argument when it sent the event. The server refuses the action as
  `evidence` unless all of them are there and equal its own values, apart from
  their labels: the control can send a value that it does not disclose, and
  the action uses the values of the person's page. A press can wait in the page
  for the answer to earlier typing. The page compares what the control
  discloses with what it showed at the press, and takes the other arguments
  when it sends the event. A value that the handler reads from its state is not
  an argument, and is the one at commit.
- **CLIENT-68.** The server session maps each confirmed delivery's
  `render_seq` for a space to the delivery's server timestamp
  `rendered_at_ms` (on SERVER-16's clock) and internal durable batch number
  $B_{\text{render}}$ without exposing that batch number on the wire
  (STORE-44). In valid gesture evidence, `rendered_positions` is no later than
  the space's current durable positions, and the delivery is valid when the
  action commits. A delivery is valid for as long as it is the latest one of
  its subscription, because the page shows it for all of that time. A person
  may think about a message for an hour before they send it. Once the server
  has sent the next delivery, the earlier one stays valid for
  `render_validity_ms` (CONN-9), in which the next one can reach the page. An
  action on a delivery that is no longer valid settles as `Refused` with reason
  class `stale-render` ([CALL-14](20-invocation-and-outcomes.md)). Activity
  that does not change what the subscription shows has no effect on this
  (CALL-13, T-CALL-1). The shell then refreshes the subscription's confirmed
  state at a new `render_seq` and asks for a fresh gesture.

  The age of a delivery does not show that anything changed, and there can be a
  change that the server has not sent yet. What the action discloses and sends,
  and what the person may do, are therefore checked against current state at
  commit (CLIENT-67, CLIENT-72).

  A press may be on its way for as long as any other event (CALL-6). One that
  an open connection held back still commits if nothing that it discloses or
  sends has changed. If the person has meanwhile done the same on another
  device, it is done twice. The control shows that its press has no answer
  yet. Over a new connection the press is refused, because it names a delivery
  of another session. CFC §6.4.4 limits the life of an intent, which the
  server makes and consumes within one transaction.

  A refused action is recorded with the state that its delivery showed.
  Rebuilding the state after $B_{\text{render}}$ under STORE-31 reads only
  `Prior values` of batches $B > B_{\text{render}}$ (all committed at or after
  `rendered_at_ms`). It is done only for a delivery no older than
  `render_validity_ms`, and STORE-64 and STORE-65 retain every batch within
  `history_window_ms >= render_validity_ms` and never trim any batch
  $B > B_{\text{render}}$ of such a delivery in an open session, even when
  $B_{\text{render}}$ itself committed before an idle span older than
  `history_window_ms`. For an older delivery the record holds no such state.

  These times are the server's. The `created_at_ms` that the evidence signs is
  the device's. It is within the bounds of
  [CALL-6](20-invocation-and-outcomes.md), as for every event, and is compared
  with none of them. It can be earlier than the delivery, because a press right
  after typing waits for the delivery that holds the typed text (CLIENT-65).
  The shell names only a delivery that it has received, and for a direct
  activation only one that holds what the control showed at the press.
- **CLIENT-69.** The digest of the signed gesture evidence is consumed in
  the transaction that commits the handler, in the monotone plane of
  LABEL-51 (LABEL-77). A redelivery of the same `(principal, target,
  client_event_id)` returns the recorded outcome (CLIENT-17, STORE-15), and
  any other reuse of the gesture evidence is refused, across a restart and
  a restore as well.
- **CLIENT-70.** The verified template declares the reviewed binding.
  The server checks the plan hash, template hash, handler, action node and
  inputs at review and at commit. The binding grants no trust in the plan
  for other purposes. A decision on a Home proposal needs its own press
  (EFFECT-54).
- **CLIENT-71.** A policy that requires a further proof of presence refuses
  the action when no verifier for that proof is configured.
- **CLIENT-72.** Authorization, grants, and labels are evaluated at commit
  against current state. For an action on a valid delivery (CLIENT-68),
  the core reconstructs the action's labeled render slice from
  `(template_hash, action_node, instance, owning_row)` in the memory image
  (retrieving historical values at that batch from retained `batch_log`
  entries under STORE-31 where needed and recording the verified slice in
  `batch_log`'s `Events` entry so audit and replay survive later trims).
  For configured members the reconstruction uses the interface versions
  and source rows at the same render batch. The core recomputes both
  `snapshot_digest` (covering the bindings'
  canonical label records, component provenance, and integrity thresholds
  under §3.8.1 and §3.8.4) and `discloses_digest`, as the owner has ruled
  ([Rulings needed](08-labels-and-policy.md#rulings-needed)). If both match
  the signed digests, the check passes even when unrelated rows, or fields of
  the owning row that the action neither discloses nor sends (CLIENT-67),
  changed after `rendered_positions`.
  If any disclosed value or required label changed, the action is refused
  and the current disclosed values are returned.
- **CLIENT-73.** An action whose policy requires it is confirmed in a surface
  the shell draws outside any pattern's box. A guest frame cannot appear
  inside it.

### Signed interactions and burst overlays

- **CLIENT-113.** High-frequency edits to `speculative-coalescing` handlers
  (LABEL-111: shared `Text` `applyChanges` handlers and pure
  value-replacement setters) on a space's main line (branch-targeted edits
  under [LIFE-70](13-lifecycle-and-migration.md#administration) always send
  discrete signed `event`s, and a `micro` or `seal` naming a branch is
  `rejected` as `invalid`) use _first-immediate, burst-chained_ signing.
  When the session has no unsealed `micro` frame in flight for the target
  and has been idle past the burst window, the edit is sent at once as a
  Tier-1 signed `event` (CLIENT-112) with zero batching delay. Further
  edits to that target open a single-target burst binding a 16-bit
  session-local `burst_slot` to `(space_digest, plan_hash, target, burst_id,
  after_burst_id, created_at_ms)` on the burst's opening `micro` frame
  (`burst_seq = 1`, using the 32-byte `space_digest` of SPACE-1 and direct
  `DATA-17` target identifiers, with `after_burst_id` naming any still-unsettled
  predecessor burst on the same target, so continuation frames `burst_seq =
  2..=max_unsealed_frames` carry only `session_slot`, `burst_slot`,
  `burst_seq`, the canonical `abi`-encoded step argument `step_bytes_i`,
  and a 16-byte keyed hash under `micro_mac_key`, CONN-26, freeing
  `burst_slot` when the burst seals or expires). Each burst runs its own
  independent hash chain from
  $H_0 = \text{SHA256}(\text{"cf-burst-init-v2\0"} \parallel
  \text{session\_anchor} \parallel \text{space\_digest} \parallel
  \text{plan\_hash} \parallel \text{burst\_id} \parallel
  \text{abi}(\text{after\_burst\_id}) \parallel
  \text{be64}(\text{created\_at\_ms}) \parallel \text{abi}(\text{target}))$,
  advancing on each accepted `micro` step $i$ as
  $H_i = \text{SHA256}(\text{"cf-step-v2\0"} \parallel H_{i-1} \parallel
  \text{be32}(i) \parallel \text{SHA256}(\text{step\_bytes}_i))$ (where
  `step_bytes_i` is the exact `abi`-encoded argument/text-delta bytes alone,
  identical across opening and continuation frames; a refused or `busy`
  step leaves $H$ unchanged, an exact duplicate `(burst_slot, burst_seq,
  step_bytes_i)` is an idempotent no-op, and conflicting bytes close the
  session with `protocol`). Because every `speculative-coalescing` burst
  composes deterministically into one canonical single-event argument (one
  composed `DATA-82` change set advancing `Text.version` by `1` under
  STORE-80, or the final setter value) and fires occurrence rules once for
  the committed burst event, sealing live and replaying the coalesced
  argument produce identical rows, versions, and rule firings.
- **CLIENT-114.** A verified `micro` frame updates the space's speculative
  live root through `apply_provisional` (STORE-88) and is broadcast to
  cleared maintained subscribers on the frame tick as a `provisional` delta
  (VIEW-93). Receiving clients layer other sessions' provisional changes
  between `confirmed_rows` and their own `pending_events` (`visible_state =
  confirmed_rows ⊕ remote_provisional ⊕ local_pending`), so collaborators
  see live typing and slider movement within one network hop plus one frame
  tick. For a `Text` field (DATA-81), provisional deltas identify each
  active provisional insertion slice by `(span_token, base_offset,
  coord_start, len)` (where `span_token` is the 16-byte opaque HMAC token
  derived from the space's mint secret, `abi(principal, target)`, and the
  retry key, and `coord_start .. coord_start + len` names each surviving
  character's immutable per-action UTF-16 creation coordinate preserved with
  deleted-coordinate tombstones through burst coalescing, STORE-88), and
  every pure-insertion text change formed while viewing an active provisional
  overlay—whether sent in a `micro` frame or in an ordinary discrete `event`
  by an idle writer, and retained across retries (CALL-10)—carries its
  durable `base_version` range together with optional `anchor = (span_token,
  coord, side)` (`Before` or `After` the observed character `coord`). Deleting
  characters created earlier within the writer's currently open burst
  coalesces directly into that open burst's `micro` stream as a collapsed
  coordinate tombstone (STORE-88), whereas any edit whose deleted or replaced
  range overlaps unconfirmed provisional characters from another burst (such
  as pressing Backspace on a rotated in-flight predecessor burst's insertion
  or deleting across another session's unsealed slice) applies at once to the
  author's local screen in `local_pending` (recording any durable range, any
  replacement text, and the targeted provisional `(span_token, coord_start,
  len)` slice—together with the local `client_event_id` or `burst_id` when
  the targeted slice belongs to the writer's own rotated in-flight
  predecessor—in `CALL-10`'s local pending queue, with subsequent local edits
  on that field queued in FIFO order behind it) and is held locally until the
  awaited burst settles or reverts: once the awaited burst commits durably
  (delivering its `span_token` slice coordinates in `frame`, `first`, or the
  author's own `Committed` delivery/redelivery frame),
  the client maps `(span_token, coord_start, len)` to its confirmed range at
  the new `confirmed_version` and sends the rebased edit(s) followed by any
  FIFO queued edits on that field, whereas if the awaited burst settles as
  `Refused` or expires without recovery, the provisional deletion portion
  collapses to a no-op (sending nothing for that edit when no durable range
  and no replacement text remain, leaving confirmed text intact, and then
  flushing any FIFO queued edits on that field); on a reconnect or `CONN-18`
  resync `first`, any slice belonging to a locally pending unsettled
  predecessor of this client stays queued until that predecessor's replay or
  `outcome` settles (resolving against its replay outcome, and reporting an
  editor conflict without deleting confirmed text if the predecessor enters
  `Unknowable`), while each awaited remote `span_token` not still in
  `provisional_snapshot` resolves against `first`'s committed `span_token`
  slice map since the subscription's prior position (VIEW-93, CLIENT-82:
  rebasing and deleting when `span_token` committed, collapsing to a no-op
  without deleting another writer's identical text when `span_token` is
  absent from complete span history, and on `HistoryUnavailable` skipping the
  unresolvable provisional deletion with an editor conflict report without
  deleting confirmed text while proceeding with subsequent queued edits whose
  base or anchor still resolves). Under DATA-82 and STORE-88, that immutable `(span_token, coord,
  side)` anchor preserves the exact observed character boundary across
  earlier-span, prefix, or interior deletions before or after observation,
  distinguishes equal retry keys across principals, and orders each connected
  anchor group as a contiguous unit against independent insertions by the
  group's earliest committed member (relocating any out-of-order orphan-child
  slices and their DATA-84 anchors via CLIENT-82 when a parent `span_token`
  commits late). Trusted surfaces continue to render strictly from
  `confirmed_rows` (CLIENT-51), so an unsealed remote edit never alters a
  reviewed action's disclosure set.
- **CLIENT-115.** A client seals its open `micro` burst with one ML-DSA-65
  signature over `"cf-batch-sig-v2\0"`, `session_anchor`, `space_digest`
  (SPACE-1), `plan_hash`, `abi(target)`, `burst_id`,
  `abi(after_burst_id)`, `be64(created_at_ms)`, `be32(to_seq)`, the burst's
  chain head $H_{\text{to\_seq}}$, and `be64(sealed_at_ms)` whenever the
  earliest of these triggers fires: an idle pause (proposed at `200 ms`),
  burst age `seal_age_ms` (proposed at `500 ms` from `created_at_ms`),
  `max_unsealed_frames` (proposed at `32`), `max_unsealed_bytes` (proposed
  at `64 KiB`), blur, or session close, or implicitly on the next discrete
  pattern `event` carrying `sealed_burst` (CALL-2; space-instance verbs of
  SPACE-25 disallow `sealed_burst` and seal any open pattern burst
  standalone first: `LiveBurst(burst_slot, burst_id, after_burst_id,
  plan_hash, created_at_ms, to_seq, H_{\text{to\_seq}})` on the same session
  while the burst is active, or `ReplayBurst(burst_id, after_burst_id,
  target, plan_hash, created_at_ms, coalesced_argument)` when piggybacking
  recovery ahead of a distinct second invocation). When `seal_age_ms`, frame
  count, or byte count fires while input continues, the client sends `seal`
  and immediately opens an independent new burst with a fresh `burst_id`,
  `burst_slot`, `after_burst_id = Some(prev_burst_id)` (whenever
  `prev_burst_id` is not yet durably settled), `created_at_ms`, and
  per-burst $H_0$ starting at `burst_seq = 1`: speculative `micro` frames of
  the successor burst apply to `live_root` at once, while same-target seals
  and replays settle in creation order (returning `busy` if
  `after_burst_id` is not yet admitted or settled, STORE-89). For an `event`
  carrying `sealed_burst`, admission reserves capacity and two consecutive
  ingress identifiers for the pair as a unit (deferring both to the next
  batch if the current batch lacks room, returning `busy` without recording
  either key if the queue is full or `after_burst_id` is unsettled, or
  responding `rejected` with class `budget` and bound `batch-pair` of
  CALL-29 without consuming either key if the pair exceeds an empty batch's
  cap under SERVER-22: on `budget(batch-pair)` for an ordinary invocation
  the client seals `burst_id` standalone first and then resends the ordinary
  event without `sealed_burst`, whereas for a reviewed action—whose signed
  gesture evidence covered the rejected `sealed_burst` descriptor—the client
  seals `burst_id` standalone first, waits for `burst_id`'s durable
  `Outcome` frame under CALL-9, applies any accompanying confirmed delta or
  VIEW-93 seal promotion in that frame—refreshing the confirmed surface only
  if its subscription had been dropped or marked for resynchronization,
  since an unchanged subscription receives no delta under VIEW-50—and then
  obtains a fresh gesture for the known-unadmitted reviewed action). Once
  admitted, the coalesced burst runs first under `(principal, target_burst,
  retry_key = burst_id)` and the discrete invocation runs second in the same
  batch under `(principal, target_event, retry_key = client_event_id)`
  (STORE-89): if the discrete invocation is refused (including under
  CLIENT-72 when a reviewed action's `discloses` set includes the field the
  burst just updated), the burst still commits durably and updates the
  trusted surface on the next frame for a fresh gesture while the discrete
  invocation records its refusal.
- **CLIENT-116.** Every open `micro` burst has a server-enforced seal
  deadline stated in `welcome` (proposed at `1,000 ms` from the burst's
  opening frame). If no valid seal arrives before the deadline, if the
  session disconnects, or if the client equivocates, the server drops only
  that burst from `live_root` (STORE-89, leaving any rotated later burst on
  its own independent per-burst chain untouched), recomputes overlapping
  provisional `Text` fields from `durable_root` plus remaining provisional
  spans, sends maintained subscribers a `reverted` delta (VIEW-93), sends
  the authoring session a `burst_expired(burst_id)` notice in `frame` even
  when the writer holds no subscription (while `outcome` under CALL-18
  reports no record for an unsealed `burst_id`), and on equivocation ends
  the session with reason `protocol` (CONN-17). Upon receiving
  `burst_expired(burst_id)`, a `rejected` response with class
  `expired-burst` (CALL-14) to a late `seal` or `LiveBurst` (including an
  implicit seal delayed past the deadline by `busy`), or a
  seal-acknowledgment timeout, the writer recovers the burst in creation
  order ahead of any rotated successor burst on the same target (waiting for
  `after_burst_id` to settle—whether `Committed` or `Refused`—before
  sending the successor's standalone recovery, and encoding `after_burst_id`
  as ordering-only rather than a `CLIENT-44` read dependency so a refused
  predecessor setter never cancels an independently valid successor under
  CLIENT-47): for a standalone burst (with no second invocation), by sending
  one ordinary signed `event` (CLIENT-112, CALL-2) with `client_event_id =
  burst_id`, `target`, `created_at_ms`, `plan_hash`, `arguments =
  coalesced_argument`, optional ordering `after_burst_id`, and `sealed_burst
  = None` (consuming one ingress identifier and recording one outcome under
  `burst_id`, STORE-89); when paired with a distinct second ordinary
  invocation, via `ReplayBurst`; and when a reviewed action carrying
  `LiveBurst` is rejected on the same session with `expired-burst` (for
  example after a `busy` retry crossed `seal_deadline_ms`) or
  `budget(batch-pair)`, so CALL-7 guarantees neither key ran, by settling
  `burst_id` standalone first, waiting for `burst_id`'s durable `Outcome`
  frame (CALL-9, applying any accompanying confirmed delta or VIEW-93
  promotion without blocking when an unchanged subscription emits no delta
  under VIEW-50, and refreshing the confirmed surface if needed), and
  obtaining a fresh gesture for the known-unadmitted reviewed action (and if
  a later burst on that `Text` field is already open, rebasing or rotating
  it cleanly). Across a reconnect with
  an unsettled reviewed action (and any burst piggybacked on it), the client
  queries `outcome` (CALL-18) for each key first: applying `Settled`,
  waiting on `Admitted`, moving to `Unknowable` (CALL-10) without replaying
  or re-prompting if `NotRecorded` has `created_at_ms < trimmed_before_ms`
  or an unjournaled restore gap (CALL-18), and when `NotRecorded` proves a
  key never ran, replaying an unrecorded `burst_id` as a standalone single
  `event` first and asking for a fresh gesture if `client_event_id` never
  ran.
- **CLIENT-93.** A view displays a membership change with `cf-access`.
  Its `value` is one `Access` record. The compiler projects each field into
  a separate scalar hole. When the record is a union, a field absent in the
  current case delivers `false`, distinct from every value of that field.
  The verifier checks the complete set of properties. A reviewed control
  discloses every field of each act it contains. Each act is shown once in
  that control. A display outside a control cannot supply evidence for it.

  The host supplies the face and the viewer's name for the principal or a
  proved profile. For an unknown principal it shows "Not known to you"
  and the last six characters. The host supplies the viewer's name for the
  space, then its title. The space identifier goes to the server for that
  lookup, so it takes public data. Without a name or a title the display
  is incomplete. Home
  supplies the viewer's persona labels and the active profiles whose
  principal the kernel attests. A profile outside the viewer's own names
  carries the unfamiliar-person warning even when it supplies a name.
  The display names the role in words and says that access includes what
  the space already holds. A link shows its use limit and expiration. A
  removal names the person and space, and deletion names the space and the
  number of members. The display has its own text and background colors.
  CLIENT-65 applies to all its words. A change during the press, including
  a change of a name supplied by the host, cancels the press.

  A reviewed control signs its displayed grants, removals and deletions in
  display order, together with the template evidence. The host resolves
  `"here"` to the subscription's space. The server reconstructs each act from
  the disclosed holes of the corresponding `cf-access` and the authenticated
  space. A handler calls `space().give`, `space().take` or `space().delete`
  with these terms. The kernel checks each change under SPACE-18. A call to
  `space().leave()` needs no review (SPACE-19).

  A view can also ask the shell to make a space or to change one with
  `cf-space-act`. Its `act` is one of five:

  | Act | The view proposes | The shell sends |
  | --- | --- | --- |
  | `create` | A pattern reference for the root, a value for each input the reference leaves unbound, and subjects with their roles | The run of [SHARE-24](23-sharing-and-invitations.md#product-protocols) |
  | `grant` | A subject and a role | `grant` |
  | `revoke` | A subject | `revoke` |
  | `leave` | Nothing | `leave`, and the steps of [SHARE-21](23-sharing-and-invitations.md#product-protocols) |
  | `delete` | Nothing | `delete` |

  Every act but `create` is on one space: the one the instance is in, or
  the one that holds what a reference the view passes names. When the
  person uses the control to create a private space with no grants,
  creation starts immediately. For a reviewed act the shell opens its own
  surface (CLIENT-73).
  The surface shows the act, the space, every proposed argument, and
  what [SPACE-18](21-spaces-and-membership.md#the-space-instance) adds.
  What the view proposed is a value a hole was sent, and it proves
  nothing. The events are the person's own: the shell builds them from
  what its surface showed and produces the zero-round-trip evidence of
  SPACE-25 for each reviewed verb, each bound to its own client event
  identifier and the session anchor, and one act of the person on a
  surface that showed several grants covers each of them. The control
  does nothing in a session with an `acts-for` link, and nothing where
  `me` shows a role that does not admit the act. A guest frame holds no
  such control and opens no such surface. The shell then sends the
  control's event to the verb it is bound to: for `create` a reference
  to the new root and the subjects that were granted, and, if the verb's
  event has an optional `texts` list of `id` and `value`, each text
  that the run gave an input of the new root. For `grant` and `revoke` it
  sends the subject and the role, and for the others an event with no
  argument. That event is a step of a run (SHARE-18) and is sent
  once. Where the act ends the person's role in the space that holds the
  pattern's instance, the step comes before the act, and in every other
  case after it. The event's arguments are arguments a client supplied
  (LANG-32) and prove nothing about what was granted, so a roster verb
  that only an owner may send declares that (SHARE-23). A handler can
  create a space directly with `createSpace(root)` (SPACE-4). Any grant
  still needs its own evidence (SPACE-18).

What a server cannot establish is stated to policy as a lower assurance
level: that the values were drawn as specified, that nothing covered them,
and that a person made the gesture. The boundary of a trusted surface is the
browser tab and the shell. It does not cover a compromised operating system.
A platform authenticator proves presence and nothing about what was
displayed.

### Links and the title

A pattern's code changes nothing of its host. It supplies values in three
declared places, and the host acts on them: the destination of an inside link,
the destination of an outside link, and a title ([LANG-138 to
LANG-140](02-pattern-language.md#views)).

- **CLIENT-108.** The _host application_ is whatever mounted the address: the
  shell, or an application that draws an address in an element of its own page
  (IDENT-22). Only the host application changes a page's location, its
  history, and its title, and only it opens a window. The shell does so for
  its own page. A mount in another application's page changes none of them: it
  hands that application each request to show an address, each request to open
  an outside location, and each title, and the application decides. An inside
  link opens nothing where the application takes no such request. No other
  path reaches the page: a template holds no script, no closure of a pattern
  runs on the main thread (CLIENT-30), and the sandbox of a guest frame admits
  neither a new window nor a navigation of its parent (CLIENT-74).
- **CLIENT-109.** For the `href` hole of an inside link the server sends the
  canonical address of what the reference designates
  ([ADDR-11](18-addresses.md#one-encoding)), written with identifiers and with
  the authority of the deployment that holds the target's space. The plan
  verifier refuses such a hole over a column that is not a reference to an
  instance or to a row (CLIENT-27). Where the viewer may not read the
  reference, or the existence of its target, the hole is refused, the client
  is sent no address, and the link is drawn as its children (DATA-61,
  ADDR-15). For a view that the page computes, the server sends the addresses
  beside the rows, by the same rule (CLIENT-49). The host acts on the person's
  own activation of the element and on nothing else: a pointer or keyboard
  event that the browser marks as trusted.
  The shell then shows the address as [ADDR-21](18-addresses.md#resolution)
  places it in a location, in a new tab where the person asked the browser for
  one, and by a session with the deployment the address names where that is
  another (ADDR-5). The client does the same with the result of a committed
  event whose result type is `Opened` (LANG-139), once, when the confirmed
  outcome arrives, for the session whose person sent the event by a trusted
  activation of a mounted control, and only while the view that sent it is
  still mounted. A predicted outcome opens nothing. Neither does an outcome
  that is refused, withheld, or undisclosed, an event sent again after a
  reconnection or a reload, or an event no gesture sent.
- **CLIENT-110.** The `href` hole of an outside link has a sink class of its
  own. The value is read as a URL (CLIENT-63), and it is refused unless its
  scheme is `http`, `https`, `mailto`, or `tel`. An `http` or `https` location
  also names a host and holds no user name and no password. The server sends the
  value only where [LABEL-109](08-labels-and-policy.md#observations) admits its
  release to the destination, and the host decides nothing about it (CLIENT-2).
  In a view that the page computes, the core makes this decision from the labels
  of the value, with the same kernel.
  A refused link is drawn as its children, and the view that has the link
  contains no URL for it. The client can still hold the row that has the
  address, for another view or to compute this one (REPLICA-10). The person and
  the display may read every field of that row. A refusal is about leading the
  person to the address.
  The anchor has the URL as its `href`, with `rel="noopener noreferrer"` and
  `target="_blank"`, so that the browser can show, copy and open it. A link in
  Markdown text has the same two attributes and no title, because a title could
  name another location. The client requests nothing from the location before
  the person activates the link: no preview, no icon, no load ahead of the
  gesture, and no lookup of its host (CLIENT-133). A browser can load a preview
  when the person holds the link down to look at it, which is an act of theirs
  too. A press on a control inside the link is no activation of the link. On the
  person's trusted activation the host application opens an `http` or `https`
  location in a new browsing context that has no opener and is sent no referrer,
  and never in the page or in a frame of the page. It hands a `mailto` or `tel`
  location to the device's program for that scheme. No surface of the host
  reviews a URL.
- **CLIENT-111.** The title of the instance the address designates is sent
  with the first screen and with each change, checked as a hole of the sink
  class of text is (CLIENT-62). The host application shows it as plain text
  where it names what is open, as the shell does in the page's title, and may
  shorten it. A title that is `undefined`, empty, or refused leaves the host's
  own name for the address. The title of an applied pattern reaches the host
  only where the mounted pattern uses it in its own. The host writes a title
  to no row and sends it to no server. A list of recent addresses that keeps
  titles keeps them on the device.

### Guest frames

A guest frame is a `cf-iframe` guest: unrestricted browser code in a
sandboxed frame, used where a pattern needs something the language does not
express. A pattern declares a guest and its contract
([LANG-133](02-pattern-language.md)). The bridge below is built from this
engine's own parts: values, rows through windows, verbs with outcomes, and
presence.

- **CLIENT-74.** The host makes a guest's frame through the `cf-iframe`
  component, from the files its guest node names
  ([PLAN-104](03-compiler-and-plan.md), CLIENT-105). The frame is a `srcdoc`
  document whose `sandbox` attribute holds `allow-scripts`, so its origin is
  opaque: it has no storage, no cookie, and no access to the page that holds
  it. The host builds the document from the guest's document, places the
  guest's script in it, and replaces each `cf-asset:` reference in the
  document with a `data:` location of that asset. The content security policy
  is written into the document by the host and enforced by the browser. It
  starts from `default-src 'none'`. It admits the one script by its hash, the
  compilation of WebAssembly, inline styles, a worker made from a `blob:`
  location, and images, fonts, and media from `data:` and `blob:` locations.
  It admits no connection, no frame, and no form target, and it states
  `webrtc 'block'`. Chrome and WebKit do not enforce that directive, and
  `connect-src` does not govern WebRTC, so the host also begins the guest's
  script with a statement that deletes the WebRTC interfaces. The statement is
  part of the one admitted script, so it runs first in every frame that script
  runs in, including one the guest nests. A `srcdoc` document
  also runs under the policy of the document that embeds it. The shell's page
  admits no inline script but its own (CLIENT-133), so the shell places each
  guest inside a _holder_: a document the server serves at `/.guest`, which
  the shell loads in a frame with the same `sandbox` attribute. The holder
  makes the guest's frame from the message its embedder sends once and passes
  it the bridge's port. It then takes only the color scheme of the page around
  it, which keeps a transparent guest transparent. It accepts messages only
  from its embedder, and only where that is a page of the server's own origin.
  A host page on another origin embeds the guest itself. The holder's policy
  has `frame-src 'none'`, and a host page that shows guests states it in its
  own. This restricts where a guest can navigate its own frame: the browser
  loads `about:srcdoc` under this policy and blocks HTTP navigation by
  `location.href`, a refresh directive, or a link click before sending a
  request, including to the shell's own origin. A guest can send no request and
  receives nothing from the network. It can still cause a browser to look up a
  host name it chose and open a connection to it
  ([open question](#open-questions)). The frame receives only the grants its guest node states (LANG-133). The
  `pointer-lock` grant adds the `sandbox` token that allows it, `gamepad` lets
  the frame read controllers, and `autoplay` lets media start with no gesture.
  A frame whose node states none has none of them. No declaration grants
  fullscreen, which would let a guest cover a surface the shell draws
  (CLIENT-73), or a camera, a microphone, a location, or a read of the
  clipboard.
- **CLIENT-133.** The server sends the shell's page with a content security
  policy that starts from `default-src 'none'`. It admits scripts from the
  server's own origin, the inline scripts written in the page by their hashes,
  and the compilation of WebAssembly. It admits no other inline script, no
  event-handler attribute, no script from another origin or from a `data:` or
  `blob:` location, and no JavaScript made from a string. Workers, frames, and
  connections come from the server's own origin. So do images and media, which
  may also come from a `data:` or `blob:` location: a file a person uploads is
  shown from a `blob:` location. A browser requests an image as soon as a page
  names it, so an address on another server could carry data out of the page
  with no act of the person. The one other source of images is the site that
  serves the background of `cf-map`. The policy admits no plugin, no `base`
  element that changes the page's address, and no form target. It names no
  exception for a development server. A host that serves the shell's build from
  its own origin sets its own policy. The policy does not protect the page
  from a script the server itself serves. The page is also sent with
  `Referrer-Policy: no-referrer` and `X-DNS-Prefetch-Control: off`. The
  requests of `cf-map` for its background name the page's origin, because the
  site that serves it asks for one.
- **CLIENT-75.** To the engine a guest is an opaque function. The host keeps
  one label per frame, which is the join of the labels of everything delivered
  to the frame since it was made and only grows
  ([LABEL-107](08-labels-and-policy.md)). Every event and every presence value
  that leaves the frame carries that label and is checked as any flow is, at
  the commit and at the relay, and the client's prediction gives the verdict
  first (CLIENT-20). The label is kept per frame because no frame reaches
  another frame's window: each guest's frame is inside a shadow tree and has
  an opaque origin, and T-CLIENT-16 proves in each supported browser that a
  guest finds no window but its parent's. In a browser where that fails, the
  host keeps one label for all the guest frames of a page. That a frame's
  output carries the join of what it was given is a ruling the owner has made.
- **CLIENT-76.** A guest is given what its guest node binds and nothing else:
  values, rows, the entries of rooms, and, where the node has them, `self` and
  `participants`. It changes things in two ways only: an event to a bound verb
  or field, and its own entry in a bound room. An event from a guest is an
  event of the session, with the session's principal, a client event
  identifier, a prediction, and an outcome. It differs from an event of the
  template in what it proves. It never carries evidence of a gesture
  (LABEL-25), so no trusted-action write is admitted from one
  ([LANG-121](02-pattern-language.md)). Its arguments have the integrity of a
  value the session's principal supplied, and not the pattern's. A row it
  names proves nothing (DATA-61).
- **CLIENT-77.** Events and presence values from a guest are input a machine
  paces (LABEL-58). The host sends a guest's events at no more than the rate
  the deployment sets for such input
  ([SERVER-25](11-server-host.md#the-sequencers-queue)), holds a stated number
  beyond it in order, and answers a call beyond that with `busy`. The server
  applies the same cap, because a modified client applies none.
- **CLIENT-78.** The bridge is designed for this engine and keeps nothing of
  an earlier bridge. A guest is given no cell, no path into a pattern's state,
  no write to a field it has no verb for, no query language, and no SQLite
  database. What it stores, it stores as rows through verbs. What it queries,
  it reads through the collections the pattern passes, and it pages and
  filters them through events bound to fields (LANG-134). What it shares
  without storing is presence (CLIENT-102).
- **CLIENT-98.** The host and a guest speak over a message channel. When the
  frame's document has loaded, the host posts one message to the frame's
  window that carries one port of a new channel, and every later message
  travels over that port. The guest accepts that one message from its parent
  window and no other, so no other frame speaks to a guest or as its host. A
  message is a value the structured clone algorithm copies, with a `kind`. The
  bridge has a version, a small integer. A guest node states the version its
  guest was built for (PLAN-104), the guest states it in `hello`, and a host
  implements every version that a plan it can load may state, because a stored
  guest is not built again when a host changes. Version 1 has these kinds:

  | Kind | Direction | Carries |
  | --- | --- | --- |
  | `hello` | Guest to host | The version, and for each collection among the inputs the first window the guest asks for |
  | `init` | Host to guest | One snapshot: each input, the entries of each room, `self` and `participants` where the node has them, the list of assets, the ambient theme, and the bounds on events, presence values, and windows |
  | `update` | Host to guest | What changed since the last message: values, rows of each collection, entries, profile records, and the theme |
  | `call` | Guest to host | A call number, a verb's name, and its arguments |
  | `outcome` | Host to guest | A call number and the call's outcome (CLIENT-101) |
  | `present` | Guest to host | A presence member's name and the session's value for it, or none to clear it |
  | `window` | Guest to host | A collection's name, a cursor, and a count |
  | `asset` | Guest to host, and back | A path or a blob reference, and in return its bytes and media type, or that there is none |

- **CLIENT-99.** `init` is sent when the guest has said `hello` and each input
  either has a value or has a reason it is unavailable (VIEW-79), which `init`
  then states in its place. A guest therefore starts from one consistent state
  and never reads its inputs one at a time. An `update` holds changes that the
  client applied in one step (CLIENT-16), so a guest never sees part of a
  commit. The host sends at most one `update` for each animation frame, and
  none while the frame is hidden: a guest that is shown again is sent the
  state as it then is. A guest is shown pending events as a template is. Its
  inputs hold the client's prediction (CLIENT-42), and the `update` that
  follows a refusal takes the prediction back.
- **CLIENT-100.** A value crosses the bridge by a fixed mapping. A boolean, a
  number, a string, and `undefined` are themselves. A `bigint` is a `BigInt`,
  a decimal is its text, bytes are a `Uint8Array`, and a literal union is its
  string. A record is an object and an array of values is an array. A blob
  reference is an object with its media type and its size, whose bytes the
  guest asks for with `asset`. A reference to a row is a _handle_: a string
  the host makes for one frame, which names the same row for as long as that
  frame lives and means nothing outside it. A guest keys its own state by
  handles. The host maps a handle to an identifier the server sent the session
  (CLIENT-18) and refuses one the frame was not given. A `Principal` is a
  handle as well (CLIENT-103). A row is an object with its handle and the
  fields that the contract's row type names, and a field the contract does not
  name is not sent. A collection is given through a window, as a list is
  (CLIENT-34). `init` holds the rows of the first window, or of the largest
  window the bounds allow where the guest asked for none, and says whether
  there are more. An `update` states the rows added with their places, the
  rows removed, the rows moved, and the fields that changed. The guest moves a
  window with `window` (CLIENT-35), and holds no row outside its windows.
- **CLIENT-101.** `call` sends an event to the verb or the field that the
  attribute binds. The host checks the arguments against the contract's event
  type and refuses a call that does not fit, without sending it. A call ends
  in one `outcome`, sent once, when it is final: `committed`, with the verb's
  result and a handle for each row the event made, each where the session is
  shown it ([CALL-11,
  CALL-12](20-invocation-and-outcomes.md#what-an-outcome-holds)); `refused`,
  with the class and the reason the session is shown; `fault`; `busy`, for a
  call over the cap of CLIENT-77; or `closed`, where the frame's plan changed
  or the frame is ending. A `busy` outcome of the server is retried by the
  client (CLIENT-24) and is not shown to the guest.
- **CLIENT-102.** A presence member gives a guest the room of the field it is
  bound to (CLIENT-94). `init` and `update` hold the room's entries, each with
  its number, the handle of its principal, whether it is the session's own,
  and its value. `present` sets or clears the session's own value. A session
  has one entry in a room whether the template, one guest, or several guests
  write it, and the last write is its value. The host checks a value against
  the contract's type and applies and publishes it as CLIENT-95 says, with the
  frame's label as the value's label (CLIENT-75), within the bounds of
  [SERVER-59](11-server-host.md#presence). In a frame whose node has no
  `self`, the session's own entry is given with no handle for its principal,
  so presence does not tell a guest who is looking.
- **CLIENT-103.** A `Principal` is opaque to a guest, as it is to a pattern's
  code ([LANG-81](02-pattern-language.md)). It crosses the bridge as a handle,
  as a row does (CLIENT-100): a string the host makes for one frame. The
  handle stands for the same principal wherever that principal appears in the
  frame, in an input, a row, an entry, a profile record, or an outcome. It
  means nothing in another frame, to another viewer, or after the frame ends.
  The host keeps the map from handles to principals, and no message gives a
  guest a principal's identifier. A guest keys what it keeps about a person by
  the handle, and compares the writer of an entry with a participant by it. It
  gives one back as an argument typed `Principal`, which the host turns into
  the principal, and the host refuses a string the frame was not given. A
  handle sent as an argument of any other type is a string that names nobody.
  What every viewer has to agree on about a person, such as a color, is
  therefore a field of a profile record or of a row, and is not computed from
  a handle. A profile record (LANG-135) crosses as an object with `id`, which
  is the handle, `displayName`, and the further fields the contract asks for.
  `self`, where the guest node has it, is the viewer. Its `id` stands for the
  session's principal, which the host states and no value of the pattern
  supplies. Its other fields are those of the bound record where that record's
  `principal` is the viewer, and are `undefined` otherwise. `participants`,
  where the node has it, holds one object for each entry of the member list
  whose subject is a principal ([LANG-129](02-pattern-language.md)), with its
  `role`, and with the fields of the bound record whose `principal` is that
  member where there is one. The `everyone` entry is no participant. A field
  the viewer may not read is `undefined`. A change of the member list or of a
  record is an `update`. A frame whose node has neither is given neither, and
  is not told who is looking (CLIENT-102).
- **CLIENT-104.** `init` lists each file under the guest's assets directory
  with its path, its media type, and its size. A guest asks for one with
  `asset` and is given its bytes, which it uses as they are or through a
  `blob:` location it makes itself. A `cf-asset:` reference in the document is
  replaced before the frame is made (CLIENT-74). The bytes of a blob reference
  among the inputs are given the same way, after the host has fetched them as
  [EFFECT-59](10-effects-and-agents.md#files-a-person-uploads) says, and they
  join the frame's label. No request leaves the frame for any of these.
- **CLIENT-105.** The client fetches a guest's files when it first mounts a
  guest node, by a request outside the socket with the session's token in a
  header ([CONN-13](17-connection-and-compatibility.md#opening-a-session)).
  The request names the plan by its hash and the file by its specifier. The
  server returns the bytes to a session that may read that revision's source
  (LABEL-96), including a row session with no subscription. A refusal and a
  missing file both give an empty `404` with `Cache-Control: no-store`. The
  client checks each file against the hash in the guest node and makes no
  frame from a file that differs. A file's bytes never change under a plan's hash, so the client
  keeps them for as long as it keeps the plan. No `first` and no `frame`
  carries a guest's file (CLIENT-86).
- **CLIENT-106.** The authoring package ships a _guest module_, which a
  guest's source imports and its build includes. It does the handshake of
  CLIENT-98, holds the current state, and types everything from the contract.
  `connect<Contract>()` resolves after `init` to an object with these members:

  | Member | Gives |
  | --- | --- |
  | `inputs` | The current value of each input. A collection is an array of the rows in its window |
  | `onChange(fn)` | A call of `fn` after each `update`, with what changed |
  | `verbs.name(args)` | A promise of the call's outcome |
  | `presence.name` | `entries`, `set(value)`, and `clear()` |
  | `self`, `participants` | The profile records, where the contract has the members |
  | `rowId(row)` | The row's handle |
  | `window(rows, cursor, count)` | Moves a collection's window |
  | `assets.bytes(path)`, `assets.url(path)` | An asset's bytes, and a `blob:` location for them |
  | `theme` | The ambient theme's values |

  The messages of CLIENT-98 are the contract, and the module is one client of
  them: a guest that speaks the messages without the module is served the
  same. The package also ships a host for tests, which speaks the same
  messages to a guest's code with no engine behind it.
- **CLIENT-107.** A frame lives for as long as its guest node is mounted.
  Unmounting ends the frame and its label. Mounting again makes a new frame,
  with an empty label, that starts from `hello`. A plan upgrade that changes a
  guest node mounts it again (CLIENT-26). A guest node inside a list has one
  frame for each mounted row, which the list's window bounds (CLIENT-34), and
  the host mounts no more frames on a page than the bound it states. When the
  session may no longer read something a frame was given, an `update` removes
  it (CLIENT-21), and the frame's label keeps what it had. A guest frame draws
  no trusted surface (CLIENT-73) and holds no space control (CLIENT-93).

## Failure modes this design rules out

| Failure | Prevented by | Found by | Evidence |
| --- | --- | --- | --- |
| Client behavior is implemented as functions in the server's process, with no browser, no component, and no element | CLIENT-1, CLIENT-9, TGT-3 | T-CLIENT-1 | C-155, C-166, A-353 |
| Component names map to plain HTML elements in place of the registered components | CLIENT-9 | T-CLIENT-1 | C-155 |
| A plan carries two encodings of one screen, and readers disagree on which is used | CLIENT-27, the single template representation | T-CLIENT-2 | C-156 |
| Every hole of a template is bound to the same column | CLIENT-27 | T-CLIENT-2 | C-156 |
| An unsupported JSX value, event attribute, or component is dropped or compiled to an empty element, with no diagnostic | CLIENT-28, CLIENT-29 | T-CLIENT-2, T-CLIENT-7 | B-111, C-025 |
| Input can bind only to a client-local string slot, and an event only to a declared handler name | CLIENT-11, CLIENT-30, CLIENT-52 to CLIENT-54 | T-CLIENT-13 | C-017 |
| Hydration is reported by constants the code under test writes, and an unrelated page is accepted as adopted | CLIENT-59 | T-CLIENT-9 | C-157, A-340 |
| A value from another space on the first screen is a full scan, not parameterized by the visible rows, and bypasses the render check | CLIENT-60, CLIENT-62 | T-CLIENT-9, T-CLIENT-10 | C-158 |
| A first screen needs a second request for templates, rows, or children | CLIENT-57, CLIENT-58 | T-CLIENT-9 | A-341, A-342 |
| A value redacted in one representation of a response is sent in another | CLIENT-62 | T-CLIENT-10 | C-160 |
| A value with no recognizable URL is admitted to a hole that loads one | CLIENT-63 | T-CLIENT-10 | C-161 |
| "Authenticated" output has no signature or keyed code, and an action token is an unkeyed hash that nothing checks | CLIENT-64 | T-CLIENT-12 | C-159 |
| Every identifier ever issued to a session, with its label identifiers, is sent on every message | CLIENT-19, CLIENT-20 | T-CLIENT-3 | C-162 |
| A prediction is a list of row operations written by hand, and not the handler | CLIENT-43 | T-CLIENT-4, T-CLIENT-5 | C-163 |
| Subtracting a rejected prediction from view state leaves negative counts when another person's edit arrived first | CLIENT-42, CLIENT-45 | T-CLIENT-4 | A-045 |
| A confirmed row arriving before its acknowledgment is shown twice | CLIENT-16 | T-CLIENT-4 | C-163 |
| A server message applied twice or out of order corrupts confirmed state | CLIENT-14 | T-CLIENT-3 | C-163 |
| A pending whole-row write hides another person's confirmed edit until it settles | CLIENT-45 | T-CLIENT-4 | C-163 |
| An event waits forever for a predecessor that never arrives | CLIENT-47 | T-CLIENT-4 | C-163 |
| Every pending event is listed as a predecessor, so an unrelated later event is canceled | CLIENT-44 | T-CLIENT-4 | C-163 |
| A refused event leaves its dependents on screen | CLIENT-47, CLIENT-48 | T-CLIENT-4 | C-163 |
| The server builds gesture evidence itself, with defaults that pass, and then verifies it | CLIENT-65, CLIENT-66, LABEL-25 | T-CLIENT-12 | B-110, C-164 |
| Evidence is unsigned, and names which stored row backs each argument | CLIENT-65, CLIENT-67 | T-CLIENT-12 | C-165 |
| Handler arguments of a trusted action come from the request | CLIENT-67 | T-CLIENT-12 | C-164 |
| A trusted action commits with an argument that differs from the one that the person's page sent | CLIENT-67 | T-CLIENT-24 | |
| A draw position later than the current position is accepted | CLIENT-68 | T-CLIENT-12 | C-165 |
| Consumed gesture digests are kept in memory only and can be replayed under a new event identifier after a restart | CLIENT-69 | T-CLIENT-12 | C-165 |
| A reviewed action waits on a pre-flight `review -> nonce` round trip, or ordinary discrete events carry no client signature | CLIENT-65, CLIENT-90, CLIENT-112 | T-CLIENT-24, T-CLIENT-32 | |
| High-frequency burst edits either block collaborator views for 250 ms or stay on collaborators' screens after the writer withholds the batch signature past the seal deadline, or leak unsealed values into a trusted surface's disclosure set | CLIENT-51, CLIENT-113 to CLIENT-116 | T-CLIENT-32 | |
| A required further proof with no configured verifier is accepted | CLIENT-71 | T-CLIENT-12 | C-165 |
| A gesture for one plan admits an action of another plan | CLIENT-70 | T-CLIENT-12 | C-165 |
| Reviewing a gesture by replaying history from a buffer that wraps during a slow review | CLIENT-72 | T-CLIENT-12 | A-050 |
| A list keeps the whole collection on the client and pages by a lookup in it | CLIENT-34, CLIENT-35 | T-CLIENT-8 | C-166 |
| A subscription's clearance is checked when it starts and never again | CLIENT-21 | T-CLIENT-11 | C-166 |
| A guest frame's policy is a string that is applied to no frame | CLIENT-74 | T-CLIENT-16 | C-166 |
| A guest sends a value it was given to a server it names, through an interface its policy does not govern | CLIENT-74 | T-CLIENT-16 | |
| The shell's page runs a script that neither the server nor the page's own HTML supplies | CLIENT-133 | T-CLIENT-37 | |
| A person types or holds a key faster than a space answers, the server's queue for the session fills, and the page sends the whole backlog again after each reconnection and never recovers | CLIENT-136 | T-CLIENT-38 | |
| A guest keys what it keeps about a person by a display name, so two people with one name share a color, a score, or an ownership | CLIENT-103 | T-CLIENT-30 | |
| A guest reads its inputs one at a time and acts on a state that never existed, and two writes that belong together commit apart | CLIENT-99, CLIENT-101 | T-CLIENT-29 | |
| A page shipped with the runtime names the caller in the request body | CLIENT-13, LABEL-24 | T-CLIENT-14 | C-167 |
| An instance, a display sink, or a commit is created per row when a list loads | CLIENT-32, CLIENT-37, D8 | T-CLIENT-8 | A-033 |
| Derived values and view trees are stored as documents | CLIENT-32 | T-CLIENT-8 | A-034 |
| The WebAssembly build grows past its budget through formatting and debugging code | CLIENT-12 | T-CLIENT-15 | A-005 |
| Scope is not carried through rendering: a draft leaks between tabs, or a preference does not follow its user | CLIENT-40, CLIENT-52 to CLIENT-55, DATA-26 | T-CLIENT-13 | B-134 |
| An action is accepted on what one screen shows, while another person's screen never shows its result | T-CLIENT-6 as an acceptance rule | T-CLIENT-6 | B-112, B-160 |
| A trusted surface is described as covering a compromised operating system | The stated boundary in "Trusted actions" | Review | A-051 |
| A later edit is applied to another row, because the server allocated rows the client did not predict and the outcome lists identifiers by position | CLIENT-46 | T-CLIENT-5 | D-003 |
| Evidence of a gesture on one item of a list authorizes the same action on another item that shows the same values | CLIENT-65, CLIENT-80 | T-CLIENT-20 | D-023 |
| The kept components import the Cell runtime, so bundling one brings it all to the client, and a text field submits during composition or keeps stale text after a reset | CLIENT-11, CLIENT-12 | T-CLIENT-15, T-CLIENT-20 | D-024 |
| A first screen over HTTP races a frame on the socket and moves the client back, and a view that a running worker adds carries a filled change list the client does not need | CLIENT-59, CLIENT-79 | T-CLIENT-20 | D-029 |
| A page in a web view holds the session's signing key and signs whatever script in it asks for | CLIENT-124 | T-CLIENT-34 | |
| Each web view of an application runs a core and a session of its own, so rows are held once per view and a gesture in one view is not predicted in another | CLIENT-122 | T-CLIENT-34 | |
| A widget shows a value on a locked device that only members of its space may read, because the value's label has no confidentiality | CLIENT-129 | T-CLIENT-35 | |
| A widget goes on showing a reader's values after the person signed out | CLIENT-131 | T-CLIENT-35 | |
| A view builds an image address from row data, and the browser sends it to that host when the view opens | CLIENT-92 | T-CLIENT-26 | |
| A pattern opens a popover, drives another element, or picks a window through an attribute nobody listed as harmful | CLIENT-134 | T-CLIENT-39 | |
| One instance in a list is removed or refused, or one sub-pattern of a page cannot run, and the whole page stops arriving | CLIENT-41 | T-CLIENT-40, T-CLIENT-42 | |
| A second press before the answer to the first one saves the same text twice, or acts on a choice that the first one has replaced | CLIENT-141 | T-CLIENT-43 | |
| A color or a path computed from row data loads another resource, or shows a value to someone who may not read it | CLIENT-137, CLIENT-62 | T-CLIENT-41 | |

## Tests

Every test in this section runs in a browser against a server in another
process, with the registered `cf-*` components. T-CLIENT-33 to T-CLIENT-35
run in a native application in place of a browser.

- **T-CLIENT-1. Real components.** A template with a button, a text input,
  and a list mounts the registered custom elements. A value typed in the
  input reaches a handler, and a value written by a handler reaches the
  input. No element under a `cf-*` name is a plain HTML element.
- **T-CLIENT-2. Templates.** A template with five holes of five columns shows
  five different values. Fixtures with an unsupported JSX expression, an
  unsupported event attribute, a style object, and an unresolved component:
  each compiles to what it means or fails to compile at its location, and
  none compiles to an empty string or an empty element.
- **T-CLIENT-3. Message order.** A `frame` delivered twice, two frames
  delivered in the wrong order, and a missing frame: confirmed state equals
  that of a fresh subscription in each case. A message contains no
  identifier that its rows do not use.
- **T-CLIENT-4. Pending events.**
  - One person creates a row, and a second gesture by the same person acts on
    it before the first outcome arrives. The first is refused. The second
    disappears in the same step.
  - A confirmed insert arrives in a frame. The row is on screen once, before
    and after.
  - Another person's confirmed edit to one field of a row arrives while this
    person's edit to another field is pending. Both fields show.
  - An event names a dependency the server never saw. It is refused at once.
  - Two unrelated pending events: refusing the first leaves the second.
  - A predicted handler throws. The page shows the handler's message, and
    nothing is sent.
  - After any generated sequence of gestures by three clients, each client's
    visible state equals a fresh subscription's.
- **T-CLIENT-5. Provisional identity.** A gesture creates a row and a second
  gesture edits it before the outcome. After the outcome the row has the
  server's identifier, the element is the same DOM node, and the edit
  applied. A handler creates a row at one site only under a condition and
  always creates a row at a second site. The client predicts only the
  second and queues an edit of it, and another commit makes the condition
  true before the server runs the handler. The edit applies to the row of
  the second site. With a prediction of a row the server does not create,
  the edit is refused and changes no row. The same holds for a handler that
  creates a row in one of two places, where another row has the ordinal of
  the predicted one, and for a row that a loop creates.
  A list shows each row with a sub-pattern. A person adds a row, and opens the
  sub-pattern of the row, types in it, and presses its button before the outcome.
  The sub-pattern stays open and keeps its elements, and the text and the press
  change the new row.
- **T-CLIENT-6. Two browsers.** In two separate browser sessions, one person
  adds another to a new room. The second person's open screen shows the room
  without a refresh. Every action in a workload's acceptance test names what
  each affected person's screen shows afterward.
- **T-CLIENT-7. Sub-patterns in a list.** A display-only card and two vote
  buttons bound to different options, each applied per row. After a reorder,
  each button's event names its own row, each card's session draft is with
  its own row, a trusted action in an item is bound to that item's row, and
  the focused element and the text being composed are unchanged.
- **T-CLIENT-8. Windows.** At 100, 1,000, and 10,000 rows, the number of
  mounted elements, the rows the client holds, and the client's heap after a
  scroll are the same. One scroll step sends one message. Loading a list
  creates no instance and no commit.
- **T-CLIENT-9. First screen.** A cold open of a room with a template the
  client has not seen: the transport counts one request and one response
  before the composer accepts input. After the core takes over, a mutation
  observer has recorded no change to the elements, and the elements equal
  those of a render by the client alone. A first frame for different rows is
  detected as a difference. Badges are read for the authors of the visible
  rows, counted at the source.
- **T-CLIENT-10. Redaction.** A hole that loads a URL is given a value the
  viewer's policy does not permit. The test searches every byte of the
  response for the value and finds none. A value from which no URL can be
  read is refused.
- **T-CLIENT-11. Revocation while subscribed.** A grant is revoked while a
  view is open. The rows leave the screen, the core's memory, and the host's
  caches.
- **T-CLIENT-12. Trusted actions.** A verified template action commits
  with a fresh signed gesture. The server refuses a mismatch in the inputs,
  evidence built
  by hand, evidence signed by a key that is not the session's signing key,
  no evidence, evidence whose arguments are bound to a row other than the
  one disclosed, positions
  later than the current ones, gesture evidence replayed under a second
  client event identifier after a server restart, gesture evidence signed
  under another session's anchor, and a required further proof with no
  verifier. A request that carries values for bound arguments does not
  change what the handler receives. A reviewed binding changed after the
  cited positions refuses the action and returns the new value, and a
  change outside the disclosure set—including a change to another field of
  the same row—does not.
- **T-CLIENT-13. Scopes on screen.** Two tabs of one person and a second
  person: a draft stays in its tab, a preference follows the person to the
  other tab, a send clears the draft, a refused send returns it, and the
  server's database holds no session-scope row. A handler that writes a
  session-scope value after it has looked through stored rows that the page
  does not hold gives the next event the value of the server's run. A button
  bound to a handler that the pattern does not return, which writes a shared
  field, commits on the server and reaches the second person. A button that
  calls a verb of another instance changes that instance's session-scope
  value in its own tab only, whether or not the page shows the instance. The
  next call reads that value, and so does a page of the instance that opens
  later in the tab. The server refuses a call whose verb reads a field or a
  list that the event names without its value. A button of a page empties a
  session-scope list of an instance that the page shows, in this tab only. Two
  calls to one instance and a call that a called verb makes each read what the
  earlier runs of the event left.
- **T-CLIENT-14. The session's principal.** An event whose body names another
  principal, sent from the browser host and from each page that ships with
  the runtime, runs as the session's principal or is refused.
- **T-CLIENT-15. Size and start.** The check fails when the WebAssembly
  build's compressed size exceeds the ceiling of CORE-17, when its time to
  first entry exceeds its budget, or when the JavaScript loaded before the
  first screen exceeds either ceiling. It warns when the WebAssembly build
  exceeds its limit in CLIENT-12, or their combined gzip size the total.
  The check launches the page twice, each time in a new browser process and
  profile. The time of the second launch has to meet the budget, and that of
  the first is only reported.
  A component bundled for the client pulls in no package of the Cell
  runtime.
  T-CORE-16 holds the size.
- **T-CLIENT-16. Guest frames.** In each supported browser, a guest that tries
  to fetch or prefetch a location, open a socket, submit a form, open a
  window, navigate its own frame to a same-origin or cross-origin HTTP URL, or
  read storage is blocked. It has no WebRTC interface, and neither does a
  frame it nests that runs its script again. It finds no window but its parent's: not a second guest
  of the same page, by any index or name. A message posted to a guest's window
  by another frame is ignored. A script that is not the one the guest node
  names does not run. After a value confidential to its viewer is delivered to
  a guest, its call to a verb that writes a field of the space is refused in
  the browser and by the server, and its presence value is not relayed. A new
  frame of the same guest, given only what the space may read, calls the verb
  and commits. A guest that sends events faster than the cap is held to the
  cap, and a call beyond the held number is answered `busy`. A guest's event
  that names a `TrustedActionWrite` field's handler is refused for want of
  evidence. A guest whose declaration grants pointer lock, a gamepad, and
  autoplay uses each, and the same guest with no grants is refused each. A
  request for fullscreen is refused whatever the declaration states.
  Each attempt to reach a location or another window is made both by a guest
  its page embeds and by one in the server's holder document.
- **T-CLIENT-37. The shell's page policy.** In each supported browser, markup
  added to the shell's page holds an inline script, an event-handler
  attribute, a script from another origin, one from a `data:` location, and an
  image and a video from another origin, and the page adds an inline script, a
  script from a `blob:` location, and a `base` element while it runs. None of
  the scripts runs, no request reaches the other origin, and the page's base
  address does not change. The same markup runs on the same page sent with no
  policy. Under the policy, a person signs in, a pattern with a guest frame is
  drawn and commits, and Members, History, Inspector, an update of the build,
  and the embedded form of the page work with no violation reported.
- **T-CLIENT-38. A long burst.** A page produces 45 events at once against a
  server that answers one at a time. The server never holds more than 16 of
  them unread, also after it answers some with `busy` and after the
  connection is lost in the middle. Each event is applied once, and in the
  order they were made where none was `busy`. The page then has no pending
  event. A busy space does not delay the events of another one.
- **T-CLIENT-17. Entries.** Applying a frame with 50 row deltas, and one with
  one, each enter the core once.
- **T-CLIENT-18. Local feedback.** The author's screen shows a vote within
  one frame at the median, measured from the DOM event to the element
  change, with the server's answer delayed by the injected round trip.
- **T-CLIENT-19. Outcomes.** A `busy` outcome for the first of three events: all
  three commit once, in order, after the stated time, and the screen keeps the
  predictions meanwhile. If the connection is lost before that time, they are
  sent at once on the next one. A `fault` outcome removes the event and its
  dependents and is not sent again. A `plan-changed` outcome loads the new plan
  in one request, mounts the changed views again, and leaves the refused action
  unapplied with a message to the person. A first event waits because its
  handler reads a home that cannot be opened. A later one that ticks an entry of
  a list in the same space commits meanwhile, and another person sees the tick.
  One that changes a title waits for the first, because the first reads that
  title, and so does one that publishes a title which a waiting event has
  changed. They commit in order when the home has opened. A `once` call that the
  first event starts does not delay the tick.

- **T-CLIENT-21. Two editors.** Two browsers type into one text field at
  the same offset and at different offsets, with one of them delayed by a
  generated amount: both end with the same text, no keystroke is lost, and
  neither caret jumps. A comment's highlight stays on its words while the
  other person types before, inside, and after it, and collapses when its
  words are deleted. A selection made while the other person's edit is in
  flight anchors the selected words. Text composed with an input method is
  sent once, when the composition ends. A client that reconnects with
  unconfirmed edits sends them and they are kept. Each sees the other's
  caret, a session that loses read access to the field stops receiving
  carets, and with presence refused both can still type. A third person
  whose role is `reader` opens the editor, is shown both carets, and has
  none. With profile records passed to the editor, each caret shows its
  writer's name, a caret of a person with no record shows none, and each
  caret has one color in every browser. Text typed into the editors of the
  two parts of one condition, of a list item, and of one instance that the
  page shows in two places reaches its own field, and both places show it.
  Letters typed just before a part closes are in the field when it opens
  again. So are letters typed just before the person follows a link, before
  an application closes the page, and without a connection before a reload,
  and each is there once.
- **T-CLIENT-20. Bindings, evidence, and the first screen.** Two approval
  cards in one list show the same amount. Evidence signed for a gesture on
  the first is sent with an event that names the second, and is refused.
  A text field does not submit on Enter during an input-method
  composition, shows the empty string after a reset when its property was
  already empty, and sends one event for one tap. A frame that arrives
  before the HTTP response of the first screen leaves the client at the
  later state. A subscription from a running worker receives no filled
  change list. A plain press, a reviewed press and a message sent from a
  change list that the worker has not taken over yet each wait. They are
  sent once if the worker renders the same screen, and refused if it
  replaces the screen. A change list with an unknown command draws nothing,
  and the worker draws the screen. A client that does not list
  `first-drawing` receives no change list in the opening view.
- **T-CLIENT-24. A reviewed action of a template.** The compiler marks
  the matching declared control. A shortcut bound to the same handler
  without an action gets no mark. A `discloses` value that fills no hole, and an argument that reads a view
  value outside the disclosure set, fail to compile, and a plan with the
  mark removed is rejected by the verifier. A trusted click or submit
  key signs the displayed binding directly. It sends one `event` and
  zero pre-flight messages. A scripted activation supplies no proof.
  Changing the disclosed title while the pointer or Space key is down
  cancels the press without signing or clearing the draft. A new press
  succeeds at once. A press on a control that is covered, transparent, cut off
  or out of view, or that confirms such a value, signs nothing and names the
  value, by pointer, by key and by a click without either. This holds too for a
  key that submits the text of a field. A press right after typing, before the
  server has answered, commits the text that stood on the page at the press, and
  a letter typed
  after it stays in its field. Until then the page shows nothing of what the
  press does. This holds for a field whose edits the page predicts and for
  one whose edits it does not. A second press before the first one's answer is
  sent only if that answer leaves the same text. When a disclosed value
  changes elsewhere in that time, or because the press makes a field report
  its text, the press is refused. The message stays when the answer to a
  letter arrives and goes with the next press. When the disclosed title
  changes after signing and before the gesture commits, the action is
  refused and the client is given the new title; when the title is changed
  and changed back to the disclosed value, or when a field on the same row
  changes that the action neither discloses nor sends, the action commits.
  When a value that it sends without disclosing it changes after the page sent
  the event, the action is refused and writes nothing, and a new press sends
  the new value. An event whose payload
  names another row than the signed gesture evidence is refused, a gesture
  signed on a session with an `acts-for` link is refused, and comparing a
  quiet space against a run in which another member commits 1,000 private
  user-partition writes at the same render age—as well as delivering at the
  end of an idle span older than `history_window_ms` versus after a recent
  private write, followed in both runs by another private write and a trim
  before acting—gives equal outcome bytes (apart from CALL-13 visible
  positions) both within `render_validity_ms` of the delivery and later: all
  of these gestures commit, because no later delivery replaced theirs. A
  gesture that names a replaced delivery commits within `render_validity_ms`
  of the next one if the disclosed value is what it was, and settles after it
  as `Refused` with class `stale-render`. A fresh gesture on the latest
  delivery then commits. A person who lost the right to act since the delivery
  is refused for that. A gesture commits on a device whose clock is five
  minutes behind the server's and on one whose clock is ahead by less than the
  bound of CALL-6. On one that is further ahead it is `rejected` as `expired`,
  as any event is.
- **T-CLIENT-25. A principal in a view.** `cf-principal` bound to the
  viewer shows the identifier IDENT-1 gives and copies that text.
  `cf-principal-input` sends an event that carries a `Principal` for a
  valid identifier and sends none for other text. A principal the viewer
  may not read is refused in the first control as in any hole. The plan
  of a pattern that uses both controls holds no string operation over a
  principal.
- **T-CLIENT-26. A file in a view.** A person picks two files. The host
  uploads both and sends one event with two entries. With the second
  upload refused, the event carries the first, and the control shows the
  reason for the second. An image and a video element show stored files
  to a second member. The page's document, its history, and the requests
  it sent hold no location with a token or a hash. A stored HTML file
  and a stored picture that holds a script, shown as an image and
  offered as a download, run no script in the shell's origin. A picture
  in an optional field is shown in the same way. A new plan that gives any
  element a text `src` is refused. A profile whose `avatar` is an address on
  another server is drawn as its initial, with no request to that server. A
  person adds a picture by its address: the pattern receives one event with one
  entry, a second member sees the stored picture, and neither browser requests
  the address. With a private address the control shows a reason and sends no
  event. A plan that names a part of the address field is refused, and an
  element around the control receives no event that tells what the person types
  there.
- **T-CLIENT-27. The space control.** A view proposes a `grant` of
  `writer` to one principal while its own elements name another. The
  shell's surface shows the principal and the role proposed, and the
  member relation gains that entry and no other. A private `create`
  with no grants opens no review. A `create` that proposes three subjects is confirmed by one act, and each `grant`
  carries zero-round-trip evidence bound to its own client event
  identifier and the session anchor. The control opens no surface in a
  session with an `acts-for` link, for a writer where the act needs an
  owner, or from inside a guest frame. The control's event reaches its
  verb once, after a `grant`, and before a `leave` of the space the
  pattern's instance is in. A generated plan whose handler sends
  `grant` an event has that event refused, because it carries no
  evidence.
- **T-CLIENT-28. Presence in a browser.** Three browsers open one board, two
  of them as one person. Each moves a pointer: the others show it, the
  board's stored rows and its batch log do not change, and no `event`
  message is sent. One drags an item and drops it: the other two show
  the item under the pointer during the drag and at its final place after, and
  in no frame at its earlier place once the drop was made. With the drop
  refused, the dragging browser shows the drag again and the others never saw
  it end. Closing one tab removes its entry in the others, and the second tab
  of the same person keeps its own. A browser that scrolls a list of rows that
  each have a room is sent the rooms of the rows in its window and no others.
  A browser that reconnects publishes again and is sent each room whole. With
  the presence relay stopped, every browser still shows and changes stored
  rows. A view that opens with a default shows each viewer as present with no
  gesture.
- **T-CLIENT-29. The bridge.** A guest built with the guest module, and a
  second guest that speaks the messages with no module, are each given one
  `init` that holds every input at one position, with an input that is refused
  stated as refused. Two rows written by one event reach the guest in one
  `update`. A collection of 10,000 rows is given through a window of 100: the
  guest holds 100 rows, moves the window, and is sent the difference. A row
  keeps its handle through a change of its fields and a move, and a handle
  from another frame is refused. A call commits and its outcome holds the
  result and a handle for the row it made. The guest's inputs show the row
  before the outcome arrives, and lose it when the call is refused. A call
  whose arguments do not fit the contract is refused without an event. A
  bundled picture, a font, and a WebAssembly module load with no request
  leaving the frame, and a `cf-asset:` reference in the document shows the
  picture. The client fetches each file once for a plan, and a file whose
  bytes differ from the node's hash makes no frame. A principal with no
  subscription that carries the plan is refused the file, in equal bytes with
  a plan that does not exist. A host given a guest node of a bridge version it
  does not implement mounts nothing and says so.
- **T-CLIENT-30. Profiles and presence in a guest.** Three members open a
  board whose guest asks for `self` and `participants`, and one of them has no
  profile record. In each frame, `self.id` equals the `id` of that viewer
  among the participants and the handle on that viewer's own presence entry.
  No message to any frame holds a principal's identifier. The handles of one
  person in two viewers' frames differ, and a frame that is made again has new
  ones. Each guest is given three participants with their roles, the member
  with no record has no `displayName`, and a record field that one viewer may
  not read is `undefined` for that viewer alone. A pattern that passes another
  person's record as `self` gives the guest the viewer's `id` and no field of
  that record. A grant adds a participant in an `update`. The guests publish
  pointers through a presence member: each is given the others' entries with
  the handles of their writers, a pointer written by the template and one
  written by the guest are one entry, and closing a tab removes its entry. A
  guest whose contract has no `self` is given its own entry with no handle and
  is given no participants. A guest sends a participant's `id` as an argument
  typed `Principal` and the handler is given that principal, and a string the
  frame was not given is refused. A handle sent as an argument typed `string`
  is stored as a string that no other frame resolves.
- **T-CLIENT-31. Links and the title in a browser.** Open the pattern of
  T-LANG-31 in the shell and in a mount inside another page. In the shell,
  activating a room's link moves the location to the canonical address of the
  room and the page's title becomes the room's title; changing the title field
  changes the page's title with no reload. In the mount, the page's location,
  history, and title do not change, and the application is handed the address
  and each title. Sending the verb by a button opens the added room once,
  after the confirmed outcome and not after the prediction; the same event
  sent by a row client, and sent again after a reload, opens nothing. A link
  whose reference the viewer may not read is drawn as its children, and the
  bytes sent to that session hold no address for it. An outside link makes no
  request before it is activated, and its activation opens a new tab that has
  no opener and receives no referrer, while the page stays. A `tel` link and a
  `mailto` link are handed to the device's program on activation. Strings with
  the schemes `javascript`, `data`, `blob`, `file`, and `cf`, an `https`
  string with a user name, and a string that is no URL each give a link that
  opens nothing. A link whose URL no rule releases is drawn as its children,
  the session's bytes hold no URL for it, and the host shows no surface. A
  synthetic click dispatched by a script in the page opens nothing. A guest
  frame that calls `window.open` or sets its parent's location opens and moves
  nothing.
- **T-CLIENT-36. A parameter of the URL.** A pattern binds `cf-url-param`
  to a session-scope field. Opening the page with the parameter shows what
  it names, and changing the field changes the URL with no reload and no
  new entry in the history. The URL opened in a second browser shows the
  same. An empty value removes the parameter. A plan that binds the event
  to a handler that writes a space-scope field is refused, as is one whose
  name is `panel` or is not a constant. A value private to the viewer
  reaches the URL, no request carries it, and a value the viewer may not
  read does not reach it. The control in a sub-pattern neither reads nor
  changes the URL.
- **T-CLIENT-22. Source on demand.** One pattern is saved with a bundle of
  1 MiB, and its plan is installed in a second space with no bundle. The
  bytes of the first screen, and of every `frame` of one recorded session,
  are equal in the two spaces. A `source` request returns the bundle byte
  for byte in the first space and says that the plan has none in the
  second. A client changes one module, sends a `save`, and shows the
  server's diagnostic at the line it names.
- **T-CLIENT-23. Labels across sessions.** Give the same number different
  meanings in two live sessions. Join the released row, field, description,
  result and refusal detail labels by value. Check a subscription delta.
  Equal commitments compare equal across numberings. Different commitments
  do not substitute for one another, and neither supplies clearance.
- **T-CLIENT-32. Key-indexed signatures, live burst overlays, and revert on
  missing seal.** Every discrete `event` and installing `save` from a
  browser or row client carries a key-indexed 3,309-byte ML-DSA-65
  signature with no repeated public key and is refused when tampered with
  or replayed across sessions. In two browsers watching a shared slider and
  a shared text note, the first edit from idle commits immediately with an
  inline signature; a subsequent burst of 20 rapid edits streams as `micro`
  frames that appear on the second browser's screen before any `seal` is
  sent while a trusted confirmation surface continues to display only
  `confirmed_rows`, and typing continuously every `100 ms` past two
  `seal_deadline_ms` intervals with no `200 ms` pause rotates bursts via
  `seal_age_ms` with zero reverts. On an implicit seal via a reviewed
  `send`, both commits succeed in one batch when `send`'s `discloses` set
  excludes the edited field, whereas when `discloses` includes the edited
  text the burst commits, `send` is refused with the newly settled text,
  and a fresh gesture on the updated surface commits (including after a
  lost frame). On `"ab"`, when writer A provisionally inserts `"X"` at
  offset 1 and writer B (both as a `micro` burst and as an idle discrete
  `event`) inserts `"Y"` before `"b"` while writer C concurrently commits
  `"Z"` at offset 0, A sealing before B yields live `"ZaXYb"` and confirmed
  `"ZaXYb"`, B sealing before A yields confirmed `"ZaYb"` and live
  `"ZaXYb"` followed by confirmed `"ZaXYb"` when A seals (and equally when A
  disconnects after B commits and replays `burst_id` on a new session; when
  A provisionally inserts `"P"` at offset 0 and `"XZ"` at offset 1 in one
  burst, B anchors `"Y"` at `X|Z`, and A deletes `"P"` before restart,
  yielding `"aXYZb"` in both retry orders; when A inserts `"PXZ"` as one
  slice at offset 1, anchoring `"Y"` at `P|XZ` *before* A trims `"P"` yields
  `"aYXZb"` in both retry orders whereas anchoring `"Y"` at `X|Z` *after* A
  trims `"P"` yields `"aXYZb"` in both retry orders, and anchoring `"Y"` at
  `XPZ|Q` before A deletes interior `"P"` yields `"aXZYQb"` in both retry
  orders; and when two principals choose the identical 16-byte `burst_id` on
  the same target to insert `"XZ"` and `"MW"` at offset 1 of `"ab"` while a
  third writer anchors `"Y"` at `X|Z` of `"XZ"`'s `span_token`, all six
  post-restart commit permutations keep `"XYZ"` contiguous and never split
  `"MW"`, yielding `"aXYZMWb"` in the four orders where `"XZ"` or `"Y"`
  commits before `"MW"`—including `"Y"`, then `"MW"`, then `"XZ"`—and
  `"aMWXYZb"` in the two orders where `"MW"` commits before both `"XZ"` and
  `"Y"`; when A provisionally inserts `"XZT"` at `a|b`, B anchors `"Y"`
  after `"Z"`, C anchors `"W"` after `"X"`, and after a restart they commit
  in separate batches `B`, `C`, `A`, durable states transition `"aYb" ->
  "aYWb" -> "aXWZYTb"` with CLIENT-82 editors converging to `"aXWZYTb"` and
  DATA-84 comment anchors on `"Y"` and `"W"` translated intact; and when a
  writer inserts `"XZ"` at offset 1 of `"ab"`, rotates under CLIENT-115, and
  presses Backspace to delete `"Z"` before confirmation, holding and
  rebasing the provisional deletion yields `"aXb"` after live sealing and
  after reconnect both when `first` arrives before the writer replays
  `burst_id` and when `first` arrives after `burst_id` already committed,
  whereas refusing the `"XZ"` predecessor leaves `"ab"`
  intact; and when B queues Backspace against A's provisional `"Z"` of `"XZ"`
  plus a follow-up insertion `"!"` after `"b"`, stalls under CONN-18, and
  resynchronizes via `first` showing confirmed `"aXZb"` at the same
  `Text.version`, B deletes `"Z"` and applies `"!"` to yield `"aXb!"` when A
  sealed `"XZ"`, leaves C's `"XZ"` intact and still applies `"!"` to yield
  `"aXZb!"` when A's burst reverted and C committed identical `"XZ"`, and on
  `HistoryUnavailable` after a `text_ops` trim reports the stale provisional
  deletion without deleting confirmed text), and A expiring without replay yields live and confirmed `"ZaYb"`,
  with `Text.version` and
  occurrence rules matching an uninterrupted seal across an intervening
  durable write. When a slider burst ending at `10` loses its `seal` and
  rotates at `500 ms` into a second burst ending at `20` that pauses at
  `700 ms` before the first burst expires at `1,000 ms`, `after_burst_id`
  holds the second seal until the first burst's standalone recovery `event`
  (`client_event_id = burst_id`, `sealed_burst = None`, consuming one
  ingress identifier and recording one outcome) commits `10`, so the slider
  settles at `20` and occurrence rules fire `10` then `20`; and when the
  predecessor burst is refused by the handler while the rotated successor
  sets `20`, `20` still commits on both the live `seal` path and the
  post-reconnect standalone recovery path without CLIENT-47 cancellation.
  Dropping a non-subscribing writer's `seal` entirely delivers
  `burst_expired(burst_id)` without stranding an already-rotated next burst
  and recovers via that standalone single `event`, as does a late `seal`
  rejected as `expired-burst`; when a reviewed `send` carrying `LiveBurst`
  is rejected on the same session—either as `expired-burst` after a `busy`
  delay past `seal_deadline_ms` or as `budget` with bound `batch-pair`
  (including when the burst edited a field outside every subscription window
  the writer holds, so `burst_id`'s standalone commit returns an
  outcome-only `frame` with zero subscription deltas under CALL-9 and
  VIEW-50)—the client awaits `burst_id`'s durable outcome frame, refreshes
  the confirmed surface when changed, and commits `send` on a fresh gesture;
  an equivocating `seal` closes the session with `protocol`; and disconnects both before
  admission and after commit of a piggybacked burst recover cleanly under
  `burst_id` and `client_event_id` without duplicating text or re-signing
  old gesture evidence.
- **T-CLIENT-33. The bridge of a native host.** In an application with a
  web view and a native handler that returns what it is sent, a page
  measures the time from sending a message to receiving its answer, for
  buffers of 64 bytes to 1 MiB, at 60 and 120 messages a second, with the
  application's main thread idle and with it busy, and with 1, 4, and 16
  web views open. It measures a message from the native side to the page
  the same way. The run reports the median and the 95th percentile of each
  on a Mac, on a phone with a 120 Hz display, and on a tablet. This test
  runs before a native host is built, and its result decides the open
  question on the bridge.
- **T-CLIENT-34. A native host.** A recorded sequence of server messages
  and gestures is given to the native build through the native host and to
  the WebAssembly build through the browser host, and the two produce the
  same change lists. With two web views on one reader, a gesture in one is
  drawn in both before the server answers, the process holds each row
  once, and each web view is sent only the changes of its own mounts. A
  web view that is hidden for ten seconds of deliveries receives one
  message when it is shown. A search of each web view's storage and script
  state finds no private key, no delegation, and no session token. With
  the network off, a view opens and draws from the replica with no
  request. A render host changed to draw other values in a reviewed
  surface than the core sent produces evidence that states the values
  the core sent. T-CLIENT-18 is met with the gesture measured in the web view.
- **T-CLIENT-35. A widget's snapshot.** A view whose values are all public
  yields a snapshot that holds them and the time, and a change to one
  writes a new snapshot. A view with one value that has a confidentiality
  yields none, and so does a view with one value that has none in a space
  with no `everyone` entry. A snapshot that existed before such a value
  arrived is removed, and one is removed when the `everyone` entry is.
  The widget's process opens no socket and does not open the replica.
  Signing out removes every snapshot of the reader.
- **T-CLIENT-39. Listed attributes.** The verifier refuses a new plan that
  sets an unlisted attribute from a constant or a hole, and accepts a stored
  one. The renderer refuses the same write in both. Both checks hold the
  same list.
- **T-CLIENT-40. Opening a part.** A page opens an instance in its space and
  one in another space on its server. A refusal and an unsupported server
  affect only their places. Self references and a pair of instances showing
  each other end in links. Only the near places of 200 open. Tab opens a
  distant place and the next Tab enters it. An arriving part preserves a
  draft and its caret. A shown editor writes to its own instance.
- **T-CLIENT-41. Drawings.** The verifier and the renderer accept and refuse the
  same literals, and the renderer the same computed values. A refused value
  removes its attribute, and the other attributes and shapes keep theirs. A
  value that the viewer may not read is refused in a drawing as it is in a
  style. A region or a list in a drawing that holds an HTML element, a text or a
  child pattern is refused, and so is a shape outside a drawing.
- **T-CLIENT-42. A part that cannot run.** A page has a sub-pattern with a
  stored field of its own, one whose button writes a stored field of the page,
  and one that contains such a sub-pattern, beside sub-patterns that work. One of
  them stands in each row of a list. The page arrives, and only the places of
  these sub-patterns show the text of CLIENT-41. The page follows a change of its
  own state. The same holds if the page can show instances, where the server
  draws the parts, except that the sub-pattern with the button is drawn there.
  A sub-pattern also gets a row with a field that only one person may read.
  Another person sees what the sub-pattern shows of the other fields. One that
  reads the field loses only its place. The row that this person gets stays the
  same for a new value of the field.
- **T-CLIENT-43. Two presses before one answer.** A person presses a button that
  saves the text of a field and empties it, twice, while the answers are held.
  One row is stored, with one message to the server and no notice. With another
  text typed between the presses, both are stored. A press that uses what the
  press before it chose acts on the new choice. A press that uses no field of
  the tab goes out at once.

## Interfaces to other modules

- [Pattern language](02-pattern-language.md) defines the JSX an author
  writes, the component bindings, and the scope types.
- [Compiler and plan](03-compiler-and-plan.md) encodes templates, lists each
  event binding's lookups and session-scope reads, and reports which handlers
  can be predicted.
- [Core execution](04-core-execution.md) provides the WebAssembly build,
  the native build a native host links, and their entry points.
- [Data model](05-data-model.md) defines identity, scopes, and state owned by
  a row.
- [Store and commit](06-store-and-commit.md) records client event
  identifiers as retry keys and returns recorded outcomes.
- [Queries, views, and rules](07-queries-views-and-rules.md) computes
  windows, deltas, and the stages of a view, and gives each operator's
  incremental form.
- [Labels and policy](08-labels-and-policy.md) decides delivery, the frame
  tick, the session's principal, and what gesture evidence must show.
- [Effects and agents](10-effects-and-agents.md) defines the `stream`
  message's content.
- [Server host](11-server-host.md) owns the transport, the session, and the
  per-session table of sent identifiers.
- [Client replica](30-client-replica.md) specifies what a client keeps
  between sessions, how it starts from that and catches up, and how it
  holds more than it shows.

## Rulings needed

This module depends on these rows of [Rulings
needed](08-labels-and-policy.md#rulings-needed), each of which the owner has
ruled: verifying a trusted action by recomputing its disclosure set, release
on a frame tick except for committed gesture updates to UI viewers,
delivering a person's gestures without a cap per pattern, guest frames as opaque
functions, what a guest frame's label starts from, the label of a presence
entry, a label check performed by the kernel in the browser on a value
computed from session-scope rows, and gesture evidence signed with the
session's signing key by the shell. The last is
evidence at the assurance of the client shell and the session's key, and the
server never mints it.

Two items remain open in that table.

| Item | Why it needs a ruling |
| --- | --- |
| Comparing hidden atoms across sessions | CLIENT-20 and CLIENT-89 allow comparisons across sessions of the same issuer on one deployment. |
| Session-scope values carried in an event and recorded as its inputs | A value that is never stored on the server by its scope is stored in the batch log when a handler reads it. |

## Open questions

- **The budget for the WebAssembly build.** The core holds the verifier, the
  executor, the kernel, and the operation library, so it is larger than an
  interpreter alone. [M8](../../history/plans/compiled-row-runtime/m8-client.md)
  checks the build against both its own limit and the combined first-screen
  limit (CORE-17). A core that does not fit is a result for the owner.
  M1 measures the time to first entry to set its budget.
- **How many handlers can be predicted.** CLIENT-49 and CLIENT-50 predict a
  handler from the rows a client holds. How many handlers in the pattern
  corpus that covers, and how large their support rows are, is counted by the
  language survey.
- **Session-scope rows in another tab.** A client that keeps a replica keeps
  session-scope rows across a reload of the same client instance
  ([REPLICA-36](30-client-replica.md#with-no-connection)). Whether a second
  tab or a second device should see a draft is for the survey.
- **Worker hop and the one-frame target.** A gesture crosses to the worker
  and back before the screen changes. T-CLIENT-18 measures whether that fits
  one frame at the 95th percentile on the reference client.
- **The numbers of presence.** The largest value, the rate of
  publication, the interval of the relay, and the entries of a room are
  configuration with no default. No target states how soon a write is on
  another session's screen.
- **A guest's own text for other readers.** A guest draws pixels, and
  nothing states what a reader that draws no frame is given in its
  place: a screen reader, a search index, or a tool that lists a space's
  content.
- **A link from a guest frame.** A guest can open nothing (CLIENT-108), and
  the bridge has no message by which it asks its host to. A pattern that wants
  one draws the link beside the frame.
- **A host name a guest chooses.** A guest can write a value into a host name
  and have the browser look that name up, which tells whoever serves the name
  what the value was. No content security policy directive covers this. In
  Chrome it happens for a navigation that `frame-src` then blocks, for
  `<link rel="preconnect">` and `<link rel="dns-prefetch">`, and for a press
  on a link. In WebKit it happens for `<link rel="preconnect">` and for a link
  with `target="_blank"`. Chrome's `Connection-Allowlist` response header
  stops each of Chrome's, and a `srcdoc` frame inherits it, but a document
  cannot state it for itself, and on the shell's own page it would also stop
  the outside links of CLIENT-110. A guest therefore needs a page of its own
  between it and the shell, served with an empty list. WebKit has no
  equivalent.
- **The reference client hardware** for CLIENT-61 is not named.
- **The cost of the bridge to a web view.** A gesture in a web view crosses
  to the application's process and back before the screen changes
  (CLIENT-120), where a browser's gesture crosses to a worker. No
  measurement of that crossing exists for current devices at 60 to 120
  messages a second, for its 95th percentile, or under a busy main thread.
  T-CLIENT-33 measures it. If it does not fit one frame, the alternatives
  are a second core in the web view that only predicts, or the browser's
  arrangement with the replica alone held natively.
- **How a web view is sent bytes.** Web views differ by platform in what
  crosses without a copy and without encoding as text. Which mechanism
  carries a gesture, a frame's changes, and a file on each platform is
  chosen from T-CLIENT-33's result and is not part of this module.
- **Changes per render host.** CLIENT-122 has the core give the changes of
  each render host apart. The entry points return one change list for
  everything mounted. Either the entries name a render host, or the native
  host splits a change list by the mount each command addresses. The first
  also serves one core for the tabs of a browser
  ([Client replica](30-client-replica.md#open-questions)).
- **A reviewed surface apart from pattern content.** CLIENT-126 draws the
  surface in the web view that draws the pattern. A web view of its own
  for it, or a control the application draws itself, would take the page
  out of what the evidence depends on. The second is decision Q22.
- **A widget that acts.** CLIENT-130 lets a widget open the application
  and nothing else. Some platforms let a widget run an action in the
  application's process without showing it. Whether that action may send
  an event, and what gesture evidence it has, is not specified.
- **A widget for values that are not public.** CLIENT-129 writes public
  values only. A platform that states whether the device is unlocked, and
  storage that is unreadable while it is locked, would allow more.
- **Which component attributes take typed object values**, such as a style
  object, is settled with the component library's owners.
