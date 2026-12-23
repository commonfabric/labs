# One session process for host applications

## Orientation

A host application written in another language reaches a row server through a
child process that holds the signed connection and exchanges one JSON object
per line. Two programs do this:

- `cf session`, in
  [`runtime/core/cf/src/session.rs`](../../runtime/core/cf/src/session.rs).
  The [Topics client](../../tasks/topics/README.md) uses it.
- `cfs-row-client`, in `src/row-client/` on the `row-runtime` branch of
  `commonfabric/cfs`. The CFS daemon starts it from `src/lib/row_client.py`.

Both are built on the client crate in
[`runtime/core/client`](../../runtime/core/client/src/lib.rs). This plan extends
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

Decisions 1, 2, 8 and 10 are approved. The others are proposed.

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

- [ ] **Event send context.** Return an event's creation time and the generation
      it was sent in. `miss_context` in the CFS client decodes journal files to
      get these.
- [ ] **Retiring an event.** Remove a journaled event that the server
      provably never recorded. Apply the crate's own `uncertain_miss` rule, hold
      the entry's lock, and refuse if a receipt has appeared. Accept a function
      that runs under the lock before the deletion, so that the caller can store
      the result first. `outcome_or_retire` in `row_client.py` implements this
      rule and the locking a second time.
- [ ] **Verified release history.** Read every page of a lineage's releases,
      verify each statement, and return the current publisher and the newest
      release that a new installation can use.
- [ ] **Read one row by reference.** Wrap the space instance's `row` view.
- [ ] **Reconnect with fresh credentials.** Let the caller supply credentials
      for each new connection, so that a renewed delegation file takes effect.
- [ ] **A pending event as its own error.** `Journal::clear` reports it as a
      general journal error, so the CFS client matches the message text. The
      other failure kinds are already in `ClientError`.

`Journal::clear`, `Client::installed_lineage`, `Client::call_reviewed` and the
labeled reads and outcomes already exist and need no change.

Move the CFS tests for these behaviors into the crate with the code.

## Stage 2: add the operations

- [ ] Reads: `resolve`, `describe`, `lineage`, `source`, `read_row`,
      `initial_release`, and `preview`.
- [ ] Writes: `create`, `save`, `set_root`, and `redeem`. Each takes an explicit
      event ID, as `call` does.
- [ ] Event recovery: `replay`, `probe`, `pending`, `clear`, and `retire`.
- [ ] Local files: `bundle`, using
      [`bundle.rs`](../../runtime/core/cf/src/bundle.rs). CFS has a copy of it.
- [ ] Options: `labeled` on reads, follows and outcomes, and `compact` to leave
      out the hex `projection`, `identifiers` and `labels`.
- [ ] The `failed` field from decision 5.

`instantiate` and `name` need no operation of their own. They are calls on the
space instance, and `row_client.py` can form them.

`retire` has an intermediate step. The process takes the lock, confirms the
miss, and writes a line with a one-use challenge. The caller stores what it
needs and returns the challenge, and the process then deletes the entry. If
standard input closes first, the entry stays.

Update the `cf session` section of the [CLI manual](../development/cf.md) in the
same change. Extend the session test in
[`runtime/core/cf/tests/directory.rs`](../../runtime/core/cf/tests/directory.rs).

## Stage 3: recovery

With `--recover`:

- [ ] The process starts without a connection and writes a `ready` line.
      `connect` asks for a new connection.
- [ ] A lost connection is replaced once, at once. If that fails, the process
      waits for `connect` or the next request. It does not retry on a timer.
- [ ] A request runs again only if it could not have reached the server. For a
      write, this means that its event is not in the journal. A reviewed call and
      `read_row` never run again: the first needs a new decision, and the second
      depends on a reference that the old session received.
- [ ] A failed write says whether its event was journaled, so that the caller
      knows whether to query the outcome.
- [ ] A follow reports `interrupted`, then sends a new first window once the
      connection is back. A refused session also interrupts it. It ends only when
      the server ends the view.
- [ ] Every connection reads the key and delegation files again.

The client crate ends a subscription whose queue fills, so test a slow reader
with several follows on the one connection. In recovery mode, such a follow is
interrupted and opened again.

`cfs-row-client` runs requests in order. Before stage 5, find the callers in CFS
that send dependent requests from different threads, and make each wait for the
reply it depends on. A caller that already waits needs no change.

## Stage 4: relayed review

A reviewed action, such as granting access to a space, needs a person's
decision on a surface that showed them its exact terms
([SPACE-18 and SPACE-25](../specs/compiled-row-runtime/21-spaces-and-membership.md)).
The server cannot check that a person made the decision. The evidence states
that the client showed the terms, so the program that holds the key is trusted
to do it.

- [ ] Without `--relay-review`, `call` declines review and `call_reviewed` is
      refused as `usage`.
- [ ] With it, `call_reviewed` writes the terms from the client crate and a
      one-use challenge. The host shows the terms outside any pattern's web view
      and returns the challenge with the decision.
- [ ] A wrong challenge, a value other than `true`, an expired review or closed
      standard input prevents submission.
- [ ] One review is open at a time. Follows and other requests continue.
- [ ] Plain `call` declines review even with the flag.

The `native` surface is proposed in the specification and waits for its open
question Q22. Follow the
[CFC correspondence procedure](../development/cfc-spec-correspondence.md) before
the first change in this stage. It classifies the change and says whether a
specification pull request comes first.

## Stage 5: move CFS

- [ ] Add offline commands to `cf` for the two that `cfs-row-client` has. One
      verifies a server description. The other verifies published releases and
      returns each verified statement with its delegation. The rule that accepts
      only CFS's device scope moves to the caller.
- [ ] Move the CFS Labs pin to a commit that has stages 1 to 4.
- [ ] Change `row_client.py` to start `cf session --recover --relay-review` and
      use its line format. Its public methods keep their signatures.
- [ ] Run the CFS tests in `tests/row_client/` against it. They cut connections,
      restart the server and kill the process during a call.
- [ ] Delete `src/row-client/` and its build, publication, attestation and
      host-bundle entries.

The journal format does not change, so events that are pending at the upgrade
stay recoverable. Test this with a journal written by `cfs-row-client`.

Until this stage lands, CFS keeps using `cfs-row-client`. Stages 1 to 4 can
merge without a change in CFS.

## Key file permissions

`cf` creates key files that only their owner can read, but it does not check a
file that it is given. `cfs-row-client` does. Apply its check to every `cf`
command in a separate change that lands before stage 5. Otherwise moving CFS to
`cf session` would remove a protection it has. An existing file with wider
permissions will be refused, and the message must name the `chmod` command that
fixes it.

- [x] Check the opened file and its directory in
      [`keys.rs`](../../runtime/core/cf/src/keys.rs).
- [x] Confirm that deployments which mount a key as a secret still start. The
      server reads its own seed in `launch.rs`, which this check does not cover.

## Order of work

The key file check and stage 1 are independent of each other. Stage 2 needs
stage 1. Stages 3 and 4 need stage 2 and both edit `session.rs`, so do them one
after the other. Stage 5 needs all of them.

## Questions for the CFS maintainers

1. Should the move wait until `row-runtime` merges into CFS `main`? Stages 1 to 4
   do not depend on the answer.
2. Is blob transfer needed? `row_client.py` describes it as not yet available. This
   plan leaves it out.

## Completion

The plan is complete when CFS runs on `cf session`, `src/row-client/` is gone,
and no CFS code reads or locks journal files.
