---
status: historical
created: 2026-12-23
archived: 2027-01-01
reason: "Executed plan; the CFS daemon runs on `cf session`, and its own row client is deleted (commonfabric/cfs#13848)."
---

# One session process for host applications

## Orientation

A host application written in another language reaches a row server through a
child process that holds the signed connection and exchanges one JSON object
per line. Two programs do this:

- `cf session`, in
  [`runtime/core/cf/src/session.rs`](../../../runtime/core/cf/src/session.rs).
  The [Topics client](../../../tasks/topics/README.md) uses it.
- `cfs-row-client`, in `src/row-client/` on the `row-runtime` branch of
  `commonfabric/cfs`. The CFS daemon starts it from `src/lib/row_client.py`.

Both are built on the client crate in
[`runtime/core/client`](../../../runtime/core/client/src/lib.rs). This plan extends
`cf session` until the CFS daemon can use it, then deletes `cfs-row-client`.
`row_client.py` stays in CFS as the daemon's typed interface.

The result is one line protocol, documented and tested beside the server it
speaks to. CFS stops building, attesting and downloading a second program. It
also stops depending on the journal's file format and locking, which are
private to the client crate.

## Differences to settle

| Subject | `cf session` | `cfs-row-client` |
| --- | --- | --- |
| Operations | `read`, `follow`, `call`, `outcome`, `cancel` | These, and those listed in stage 2 |
| Requests | Concurrent on one connection | In order on one connection, with another connection for each follow |
| Lost connection | The caller starts a new process | Replaced once, at once. Follows open again when the server is reachable |
| Server unreachable at start | The process exits | The process starts and waits for a request |
| Reviewed actions | Declined | The host can relay a person's decision |
| Deployment identity | Optional | Required |
| Key and delegations | Read once | Read again for each connection |
| Key file permissions | Not checked | Refused if another user can read or write the file, or write its directory |
| Failed request | `reply` with a `status` | `error` in place of `ok` |
| Malformed line | Ends the session | Reported, and the session continues |

## Decisions

Decisions 1, 2, 8 and 10 are approved. The others are proposed, and the
implementation follows them.

1. **Follows share the session's one connection**, as they do in `cf session`
   today.
2. **A host can relay a person's approval of a reviewed action** through the
   session, as `cfs-row-client` allows.
3. **Extend `cf session`. Add no second binary.** `cf` already contains the
   client crate, the compiler and the bundle reader, and CFS already installs
   `cf` from the same Labs commit.
4. **Today's behavior stays the default.** New operations are available in
   every session. Recovery and review each need a flag, so an existing script
   gains neither by upgrading.
5. **Keep the `{"id", "reply"}` line format.** Add `"failed": true` to the line
   of a request that did not succeed, so that a caller does not need a list of
   the statuses that mean failure. `row_client.py` adapts to this format. A
   malformed line still ends the session.
6. **`--recover` turns on recovery.** It requires `--deployment`. A process that
   reconnects by itself must not sign for a server that the caller did not name.
7. **`--relay-review` turns on review.** It is separate from `--recover` and from
   the existing `--confirm-stdin`, which reads a typed `yes` from a terminal.
8. **Every `cf` command refuses a key file that other users can read or write.**
   See [Key file permissions](#key-file-permissions).
9. **CFS policy stays in CFS.** Labs verifies signatures and history. CFS decides
   which delegation scopes it accepts.
10. **Requests run concurrently**, as they do in `cf session` today. There is no
    mode that runs them in order.

## Stage 1: complete the client crate

Each item replaces code that CFS keeps because the crate lacks a public
function. None changes the wire protocol.

- [x] **Retiring an event.** `Client::retire` decides whether the server provably
      never recorded an event, with the crate's own `uncertain_miss` rule. It
      then holds the entry's lock, so that the caller can store the result before
      the entry is removed. `miss_context` in the CFS client and
      `outcome_or_retire` in `row_client.py` implement this rule and the locking a
      second time. It covers calls, redemptions and saves. The server cannot be
      asked about a `create` or `set_root`, so those are replayed.
- [x] **Verified release history.** Read every page of a lineage's releases,
      verify each statement, and return the current publisher and the newest
      release that a new installation can use.
- [x] **Read one row by reference.** Wrap the space instance's `row` view.
- [x] **A pending event as its own error.** `Journal::clear` reports it as a
      general journal error, so the CFS client matches the message text. The
      other failure kinds are already in `ClientError`.

`Client::connect` already takes the credentials for each new connection, and
`Journal::clear`, `Client::installed_lineage`, `Client::call_reviewed` and the
labeled reads and outcomes already exist and need no change.

Move the CFS tests for these behaviors into the crate with the code.

## Stage 2: add the operations

- [x] Reads: `resolve`, `describe`, `lineage`, `source`, `read_row`,
      `initial_release`, and `preview`.
- [x] Writes: `create`, `save`, `set_root`, and `redeem`. Each takes an explicit
      event ID, as `call` does.
- [x] Event recovery: `replay`, `probe`, `pending`, `clear`, and `retire`.
- [x] Local files: `bundle`, using
      [`bundle.rs`](../../../runtime/core/cf/src/bundle.rs). CFS has a copy of it.
- [x] Options: `labeled` on reads, follows and outcomes, and `compact` to leave
      out the hex `projection`, `identifiers` and `labels`.
- [x] The `failed` field from decision 5.

`instantiate` and `name` need no operation of their own. They are calls on the
space instance, and `row_client.py` can form them.

`retire` has an intermediate step. The process takes the lock, confirms the
miss, and writes a line with a one-use challenge. The caller stores what it
needs and returns the challenge, and the process then deletes the entry. If
standard input closes first, the entry stays.

Update the `cf session` section of the [CLI manual](../../development/cf.md) in the
same change. Extend the session test in
[`runtime/core/cf/tests/directory.rs`](../../../runtime/core/cf/tests/directory.rs).

## Stage 3: recovery

With `--recover`:

- [x] The process starts without a connection and writes a `ready` line.
      `connect` asks for a new connection.
- [x] A lost connection is replaced once, at once, if there is a follow to
      reopen or a request to run again. Otherwise, or if that fails, the process
      waits for `connect` or the next request. It does not retry on a timer.
- [x] A request runs again only if it could not have reached the server. For a
      write, this means that its event is not in the journal. A reviewed call,
      `read_row` and `replay` never run again: the first needs a new decision, the
      second depends on a reference that the old connection received, and the
      event of the third may have arrived.
- [x] A failed write says whether its event was journaled, so that the caller
      knows whether to query the outcome.
- [x] A follow reports `interrupted`, then sends a new first window once the
      connection is back. A server that refuses the new connection also interrupts
      it. It ends only when the server refuses or ends the view.
- [x] Every connection reads the key and delegation files again.

The client crate ends a subscription whose queue fills, so test a slow reader
with several follows on the one connection. In recovery mode, such a follow is
interrupted and opened again.

`cfs-row-client` runs requests in order. Before stage 5, find the callers in CFS
that send dependent requests from different threads, and make each wait for the
reply it depends on. A caller that already waits needs no change.

## Stage 4: relayed review

A reviewed action, such as granting access to a space, needs a person's
decision on a surface that showed them its exact terms
([SPACE-18 and SPACE-25](../../specs/compiled-row-runtime/21-spaces-and-membership.md)).
The server cannot check that a person made the decision. The evidence states
that the client showed the terms, so the program that holds the key is trusted
to do it.

- [x] Without `--relay-review`, `call` declines review and `call_reviewed` is
      refused as `usage`.
- [x] With it, `call_reviewed` writes the terms from the client crate and a
      one-use challenge. The host shows the terms outside any pattern's web view
      and returns the challenge with the decision.
- [x] A wrong challenge, a value other than `true`, an expired review or closed
      standard input prevents submission.
- [x] One review is open at a time. Follows and other requests continue.
- [x] Plain `call` declines review even with the flag.

The `native` surface is proposed in the specification and waits for its open
question Q22. Follow the
[CFC correspondence procedure](../../development/cfc-spec-correspondence.md) before
the first change in this stage. It classifies the change and says whether a
specification pull request comes first.

## Stage 5: move CFS

- [x] Add offline commands to `cf` for the two that `cfs-row-client` has:
      `cf verify description` and `cf verify releases`. The second returns each
      verified statement with its delegations. The rule that accepts only CFS's
      device scope moves to the caller.
- [x] Name the plan of every window in `plan_hash`. The daemon refuses a window
      of a plan that it did not expect.
- [x] Continue a follow when its pattern is updated. The server ends it with the
      same answer as a view that may no longer be read, so the session asks once
      more.
- [x] Interrupt a follow, and keep it, when a window cannot be decoded or the
      server is busy.
- [x] Follow more views than the 64 subscriptions that a server allows one
      session. `cfs-row-client` opens a connection for each follow. `cf session`
      opens further sessions on its one connection.
- [x] Limit the requests of a session that wait for an answer. A server ends a
      session whose mailbox of 32 messages is full, and requests run
      concurrently.
- [x] Move the CFS Labs pin to a commit that has the changes above.
- [x] Change `row_client.py` to start `cf session --recover --relay-review` and
      use its line format. Its public methods keep their signatures.
- [x] Run the CFS tests in `tests/row_client/` against it. They cut connections,
      restart the server and kill the process during a call.
- [x] Delete `src/row-client/` and its build, publication, attestation and
      host-bundle entries.

The journal format does not change, so events that are pending at the upgrade
stay recoverable. Test this with a journal written by `cfs-row-client`.

Until this stage lands, CFS keeps using `cfs-row-client`. Stages 1 to 4 can
merge without a change in CFS.

## Key file permissions

Every `cf` command refuses a key file that other users can read, change or
replace, and says what to change. `cfs-row-client` has a similar check, which CFS
keeps when it moves to `cf session` in stage 5.

- [x] Check the opened file and every directory on the way to it in
      [`keys.rs`](../../../runtime/core/cf/src/keys.rs).
- [x] Confirm that deployments which mount a key as a secret still start. The
      server reads its own seed in `launch.rs`, which this check does not cover.

## Order of work

The key file check and stage 1 are independent of each other. Stage 2 needs
stage 1. Stages 3 and 4 need stage 2 and both edit `session.rs`, so do them one
after the other. Stage 5 needs all of them.

The move lands on the `row-runtime` branch of CFS. Blob transfer is left out,
since `row_client.py` does not offer it to the daemon.

## Completion

The plan is complete when CFS runs on `cf session`, `src/row-client/` is gone,
and no CFS code reads or locks journal files.
