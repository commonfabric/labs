# Render-only WebView

The app selects an address and calls `ui_web_open` on its session. Each WebView
gets one mount and one blocking `ui_next` reader. The app passes page messages
to `ui_event`, stops the mount with `ui_stop` and calls `ui_surface_close` after
the reader has returned. Switching reader or address creates a fresh mount and
document. The page uses the browser renderer, browser ABI codec and component
bindings. It has no lease, credentials, network transport or engine. Treat every
page message as untrusted.

## Package and check

Run these commands from this directory. The Apple and Android builds call the
same build script. A browser check needs the runtime client test browsers. The
last command exercises the Swift coordinator and WKWebView with a test transport
on macOS.

```sh
export OUT=$(mktemp -d)
bash build.sh
deno check --frozen *.ts
deno run -A --frozen verify.ts "$OUT/render.html"
deno run -A --frozen verify.ts "$OUT/render.html" --webkit
bash verify-apple.sh
```

Optionally pass a file containing a base64 success reply from the Topics board
test fixture after the HTML argument, before `--webkit`, or as the first
argument to `verify-apple.sh`. The board fixture has an empty list and a Close
button. These checks exercise the packaged renderer independently of the server.

Pin the generated `render.sha256` value in the app at build time. Apple builds
set `SWIFT_PIN` to an absolute path for the generated Swift constant. At mount,
verify the exact bytes of the bundled `render.html` against the pin. Then add a
fresh script nonce before the first `; style-src` in the document policy. Use 18
random bytes encoded in base64. Only the two approved scripts in a sandboxed
guest document receive that nonce. Its own CSP separately requires their hashes.
The parent document blocks connections, inline handlers and remote resources.
The app must prevent navigation, reject subframe access to the application
channel and clear the mount after a failure.

## Multiple mounts

The directory and each space queue use the same browser session ID for a
connection. Opening a member view, closing the last mount and opening another
view all preserve that ID. Another connection from the same signer has its own
ID. A page cannot supply the ID or select the queue.

Two web views on the same reader can show overlapping windows. In the Rust core,
confirmed snapshots share identical input rows, labeled view rows and decoded
values for the same installed instance and partition. A pane can reorder its
rows, or release them when closed, without changing the other pane. The core can
allocate temporary copies while checking a frame. Each web view still owns its
own renderer and DOM.

## Transport

Each message is a JSON string. Binary fields use padded standard base64. On
Apple the main frame posts to `webkit.messageHandlers.fabric` and the host calls
`window.fabricReceive(message)` with a structured argument. On Android the host
transfers a private `WebMessagePort` to the main frame once after load. Port
traffic uses the same messages in both directions.

1. The page sends `{kind:"ready",visible}`. The host can send one
   `{kind:"configure",features,guests?}` before delivery. Features are opt-in
   strings from `review`, `navigation` and `files`. Guest support separately
   requires `guests:{viewer,bounds}` with the authorized viewer and
   [guest bounds](../../../base/pattern-language/guest/).
2. The host sends `{kind:"changes",seq,data}` with a consecutive sequence
   starting at one. Data is one complete successful CRAB tick reply for this
   reader, including template registrations and changes. Keep publications,
   session state and other readers' data native. The page acknowledges
   `{kind:"applied",seq}` on a visible animation frame after applying the batch.
   The host has one outstanding batch. The page sends
   `{kind:"visibility",visible}` on visibility changes and defers an outstanding
   acknowledgment while hidden. The host pauses delivery while hidden and
   resumes from the acknowledged baseline. When hiding a pane without removing
   the WebView, send `{kind:"visibility",visible}` to the page too. The page
   reports the combined visibility of the document and pane.
3. A component sends `{kind:"gesture",seq,data}` with the browser ABI's encoded
   gesture. Resolve the live mount, binding, reader, labels and input at the
   host before dispatch. Reject stale, hidden, guest and reviewed bindings on
   this route. Navigation sends `{kind:"navigate",seq,address,newTab}` to the
   app for authorization.
4. On lease loss send `{kind:"reset"}` and close any native prompt. The page
   retires the renderer, guest ports, pending service calls and frame
   acknowledgment. It announces `ready` again with the current pane visibility.
   Send a fresh configuration and restart sequence numbering at one. The host
   also resets the page when it mounts the view again on the same connection.
5. The host sends `{kind:"notice",text}` to say what happened to the person's
   last action. The page shows the text above the pattern, outside the element
   that the pattern draws. A null `text` removes it.
6. The page clears the renderer on `{kind:"close"}`. On invalid delivery it
   clears the renderer and sends `{kind:"error",reason}`. Retire that mount.

## Outcomes and pattern updates

The host keeps the event ID of each action until it knows the outcome. A refused
or failed action, and one whose result the person may not see, leaves the page
mounted with a notice. The host answers every other outcome with a new mount,
because the mounted core still shows a prediction for that action.

After a `busy` answer, a lost connection or a new mount, the host asks the
server for the outcome of each open action, in the order that the person took
them. Until it has the answers, the page refuses further actions and says that
it is checking. An ordinary action that never reached the server is not sent
again. Its gesture belongs to the retired mount, so the notice says that it did
not run.

A save that changes a pattern ends the session of every open view of it. The
host connects again and mounts the new plan. When the server ends only the view,
or sends it from another plan, the host resolves the address again. If the
instance runs a new plan, the host mounts it. If the plan is the same, the
refusal is final and the page closes. A `busy` refusal is retried after the
delay that the server states. The [update test](update.ts) in `--verify-native`
saves a new version while a page and a data feed are open.

## Pending display values

A page may add a local `display` number to an ordinary gesture with a
[checked display](../../../docs/common/patterns/compiled.md#show-a-pending-action).
The host pairs that number with the event returned by its mounted core. Only an
ordinary event accepted by the mounted core can start a preview. The host paints
before waiting for submission capacity. A receipt can reach the writer before
the engine applies its frame, so the host checks which events are still pending
in the engine. A busy outcome leaves the event pending until its outcome is
known. A new mount clears every preview. Reviewed controls use the confirmation
path.

A change batch may include `start` for one display and `ended` for a list of
displays. A skipped preview also appears in `ended` to release its capture. The
page applies confirmed changes, removes ended previews and then starts the next
preview. When there are no render commands the host sends `{kind:"display",seq}`
with those fields at the current sequence. This leaves outstanding asset
requests and taps valid and needs no render acknowledgment. Only local numbers
cross the bridge. The page retains at most 32 candidate gestures. The host
tracks at most 32 displays per mount.

The [ballot test](vote.ts) in `--verify-native` stops the disposable server
before each Lunch Poll vote. WebKit measures DOM click to tally mutation on one
clock. The driver checks the pressed state, count and busy indicator, then
resumes the server and checks the settled count. It also clears an empty ballot
to exercise a settlement with no render commands. The test reports the median
against a 60 Hz frame. The measurement includes the test driver and Rust host.
Physical display timing needs a separate device run.

## Offline text

After `ready`, a disconnected host can send `{kind:"stored",text,expires}`
instead of configuring a live page. The page marks the copy as stored and
read-only and inserts the string as plain text. It accepts only visibility,
reset and close messages in this state. It clears the copy at the absolute
deadline in Unix milliseconds. Reconnection and revocation reset the page. The
shared native session can reconnect in the background. Opening a stored page
requires no network response and creates no event authority.

Both the reader and deployment must opt into retention. The engine recognizes a
single verified template of plain text and basic formatting elements. It
excludes attributes, events, nested views, guests, support data, parameters and
reader-specific storage. A separate subscription to the same instance's `[UI]`
export checks the plan and view and supplies the complete labeled window. Only
one public row with direct string fields qualifies. The native replica stores
the checked layout and confirmed row under the reader and deployment, with the
deployment and credential deadlines. A missing label, changed binding, reference
or nonpublic field withdraws the copy. Live commands, receipts and predictions
stay out of the copy.

The [bulletin fixture](passive/main.tsx) in `demo.py --verify-native` checks the
first live paint, a restart against a silent endpoint and removal on sign-out.
The browser tests check literal display of markup and expiry.

## Guest scope in the demo

The native demo enables review and configures `guests.readOnly`. It serves the
declared HTML and JavaScript of a mounted guest with public string inputs, no
extra assets or grants and no events. The lease checks the mount and space
before and after the read. The client checks the file's size and digest and the
host checks that the same declaration is still mounted. The guest receives no
profile, presence, file or write access. A missing key or changed mount cannot
authorize another plan's files.

The [read-only fixture](read-only/main.tsx) runs in the disposable space of
`python3 scripts/native-ui/demo.py --verify-native`. Its WebKit check reads a
public message and tests refusals for an unrelated source file, a different
plan, a file request and a guest call. The in-browser fixture in `verify.ts`
separately tests event routing using a synthetic service.

## Review and optional services

For a reviewed binding the page sends
`{kind:"review",seq,id,node,handler,view,windowId,owningRow?,data}`. The host
checks the pairing and disclosure against the current authorized delivery. Only
the native app receives `{kind:"confirm",seq,id,text}` from the engine. It
consumes that message locally, shows the terms in a native prompt and calls
`ui_web_decide` with the decision. The page cannot confirm a review. The engine
clears a pending request with `{kind:"cancelled",seq,id}` to allow a retry. A
new delivery, hiding or retirement also invalidates a review.

Only enable the following requests for mounts where the native engine implements
and enforces the operation. Each includes `id` and `seq` and has a single
`{kind:"result",id,...}` reply. A refusal can omit the payload.

- `asset` takes `plan,specifier` and returns `data`. Restrict the plan and file
  to an authorized guest mount. The shared loader checks lengths and content
  digests before constructing the opaque sandbox.
- `guest` takes `frame:{plan,instance,firstBinding}` and `data` and returns
  `status` of `committed` or `refused`. Check the exact mounted frame, declared
  event, binding range, grants and labels on the host. The frame never receives
  the parent channel.
- `file` takes `location:{view,row,column,path?}` and returns `mediaType,data`.
  Resolve the location and enforce read permissions natively.
- `upload` takes `mediaType,data` and returns
  `hash,space,mediaType,size,receipt`. The hash, space and receipt are hex
  strings. The page checks the 4 MiB limit before reading a selected file. The
  host must enforce its own quota and validate ownership and receipts.
