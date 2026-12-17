# Native UI subscription experiment

This local demo runs the compiled row server, Ratatui and macOS SwiftUI on
fictional data by default. Studio light also opens a loopback web panel. Both
native clients follow a single native view on a separate presentation pattern.
Topics keeps its original exports and web UI. Studio light announces its
preferred presentation.

## Run

Use macOS with Xcode, Python 3.10 or later, Deno and Rust via rustup. From the
repository root run

```sh
bash scripts/native-ui/prepare.sh
bash scripts/native-ui/Demo.command --verify
bash scripts/native-ui/Demo.command
```

Select Topics or Studio light. In Ratatui press 1 through 3 to select a
discussion, c to compose, Esc to cancel and Return to send. Use h and l for the
light. Press k, click Lock brightness in SwiftUI or click Lock this light in the
browser to freeze that level until the demo exits. Restart the demo for a fresh
light. Press q to close both clients. Each launch creates a disposable loopback
server. Noor and Eli use separate sessions of the same signing key.

The verification run drives both hosts through live subscriptions and signed
writes. It checks restrictions on fields, row existence, session roles and
verbs. A test fixture can tighten the transient provider projection before query
evaluation. A subsequent write checks that the two streams close on loss of
access. On three separate lights, the test drives a Ratatui activation, a
SwiftUI activation and a web bridge request. It also checks that ordinary calls,
changed disclosures, template replacements, switched providers, stale frames,
other sessions, read-only access and restricted fields cannot complete the lock.
The temporary directory and snapshots disappear on exit.

## Topics in WebGL

Run the constellation view with a WebGL 2 browser. The demo starts with seven
fictional discussions. Select a star or use the search field. Edit the heading
with the pencil and press Return, or send a reply to add an orbiting light.
Control-C closes the disposable server. Use `--no-open` to print the local URL
without launching a browser.

```sh
bash scripts/native-ui/prepare.sh
bash scripts/native-ui/Demo.command --gpu
bash scripts/native-ui/Demo.command --verify-gpu
```

The verification command checks two independent subscriptions, live edits and
rejection of expired or cross-session actions. It exercises the browser bridge
without running a GPU.

To try a larger board, supply a trusted local export containing only public
Topics with contiguous numbers. The importer calls the provider's verbs on a
fresh loopback space. It assigns new timestamps and uses the export's original
activity order for navigation. The title index and oversize reply attachments
are public fixture data outside the signed subscription. Never use private data
with this importer. A reply that exceeds the single-event fuel budget gets a
content-addressed placeholder in the board, expanded locally by the GPU host.

```sh
bash scripts/native-ui/prepare.sh --release
bash scripts/native-ui/Demo.command --gpu --release --snapshot "$HOME/cf-snapshots/topics-board-snapshot.json"
```

`authored/Topics.tsx` defines `[UIgpu]` next to the terminal and SwiftUI
presentations. The scene pins a bundle of pass definitions, shaders and CSS from
`authored/`. The generic client rasterizes text into textures and exposes
focusable controls for the points. The browser follows one seven-item window at
a time. Paging or searching starts a new subscription. Titles refresh when their
window is displayed. Detail shows the first 128 replies. The GPU bridge supports
ordinary actions only.

## Scope

- The authored TSX in `authored/` goes through `lower.ts`. The generated
  patterns in `control/` and `presentation/` contain the views and a closed
  graph. The demo supports a single same-space provider, a nonempty first window
  and a numeric cursor. Zero requests the authored default.
- The installer checks public contracts and writes trusted metadata for this
  private server. The server reads the graph on each evaluation. Treat this
  directory as server code. Use only trusted local fixtures. The public schema
  still describes an internal record.
- `runtime/core/server/src/directory/application/native.rs` evaluates provider
  queries under the caller and transfers labeled data into the presenter. A
  provider change recomputes each subscribed root. The generic host transport in
  `render.py` follows the target and sends signed calls.
- Ordinary controls carry arguments for a new signed event. The server withholds
  those controls when the composition sees confidential data.

## One reviewed action

The light provider protects its locked field with
`TrustedActionWriteWithIntegrity`. The presenter mounts `<TrustedLock />` once
under each root. The lowering pass places the bytes of the matching template
from `trusted/` in its graph. The web example uses the named output `webPanel`
and a local web renderer. The original `[UI]` still points to the provider. The
regular browser shell does not handle this experiment.

The installer checks each template against the separately maintained SHA-256
pins in `trusted/endorsements.json`. It registers the approved fixture provider
and the presenter plans. The shell checks its own pin, reserves the control and
binds activation to a single displayed frame. The experimental session operation
`gesture` is available only to a host with `CF_NATIVE_SHELL` set to its local
registration. Never expose this signing channel to patterns.

The outer signed review identifies the presenter subscription, view, delivery,
platform template and provider. The inner gesture binds the provider contract,
row, disclosure and event ID. With `CF_NATIVE` set, the server checks the live
receipt, repeats the composition under the caller at admission and requires the
same disclosed terms. The existing CFC review verifier checks the write and the
sequencer records the claim. An expired receipt requires reopening the view. A
stale review can leave a pending entry in the disposable CLI journal.

This experiment supports one zero-argument action over a public numeric value
and a boolean guard on one space-scoped row. A confidential disclosure fails
closed. The installer, local renderer, signing process and their files are
trusted. The protocol cannot prove that the signer drew the approved pixels or
that someone pressed the control. Production use needs authenticated
installation metadata, an isolated trusted surface, protected signing keys,
review renewal and labeled capture support. Use fictional data only.
