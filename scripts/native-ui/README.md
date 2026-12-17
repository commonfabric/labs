# Native UI subscription experiment

This local demo runs the compiled row server, Ratatui and macOS SwiftUI on
fictional data. Both clients follow a single native view on a separate
presentation pattern. Topics keeps its original exports and web UI. Studio light
announces its preferred presentation.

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
light. Press q to close both clients. Each launch creates a disposable loopback
server. Noor and Eli use separate sessions of the same signing key.

The verification run drives both hosts through live subscriptions and signed
writes. It checks restrictions on fields, row existence, session roles and
verbs. A test fixture can tighten the transient provider projection before query
evaluation. A subsequent write checks that the two streams close on loss of
access. The temporary directory and snapshots disappear on exit.

## Scope

- The authored TSX in `authored/` goes through `lower.ts`. The generated
  patterns in `control/` and `presentation/` contain both views and a closed
  graph. The demo supports a single same-space provider, a nonempty first window
  and a numeric cursor. Zero requests the authored default.
- The installer checks public contracts and writes trusted metadata for this
  private server. The server reads the graph on each evaluation. Treat this
  directory as server code. Use only the included fixtures. The public schema
  still describes an internal record.
- `runtime/core/server/src/directory/application/native.rs` evaluates provider
  queries under the caller and transfers labeled data into the presenter. A
  provider change recomputes each subscribed root. The generic host transport in
  `render.py` follows the target and sends signed calls.
- The server checks disclosure before releasing display data. The clients cannot
  preserve labels on protected action arguments. The server withholds those
  controls. Public controls carry a template for a new signed provider event.
  Signing does not establish trusted gesture evidence.
- Production use would require verified graph metadata, server-side capture
  review, an endorsed native surface for trusted gestures, and lifecycle
  handling for previously displayed data. Do not use private boards.
