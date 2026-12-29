# A button works the same wherever its pattern is shown

What a handler can do no longer depends on whether its pattern is opened alone,
embedded, called by another pattern, used by an agent or run by `cf test`.
Somebody who may only read a list can use every control that changes only their
own view. One implementation runs events, one function finds the inputs of a
person, and a front page is an instance like the others. This carries out
statements 3, 8 and 12 and check 3 of the guide.

**Assumes:**

- Writing one's own `PerUser` value needs only the role `reader`. If it needs
  `writer`, one line of `needed_role` changes.
- A pattern that is called, and that the tab does not show, starts with the
  defaults of its `PerSession` values. If the call should fail instead, change
  4a refuses it.
- A person who can only read does not start a run or a request that costs the
  creator money, until plan 6 has a limit for each person. If they may, the
  sentence about requests in change 1 goes.

## Today

Paths are in `runtime/core/server/src/` unless they start with `runtime/`.

**On the server.** `serve_with_permit` (`directory/routing.rs`) takes the
space's turn, and `invocation` (`directory/engine.rs`) chooses. *The queue* runs
`Live::engine_turn`, `queue/worker.rs`, `SpaceCore::batch`,
`BrowserBindings::evaluate` (`exec_core.rs`), and `Transaction::deliver`
(`exec_core/dispatch.rs`) for calls. *The directory* runs
`Live::invoke_application`, `Execution::run`, `prepare` and `commit_batch` in
`directory/application/event.rs`. The choice depends on who sends the event,
what the handler does, whether any rule of the plan acts as its writer, whether
the server has peers, how the page is delivered, what came with the press, and
whether the plan belongs to the system. So adding a rule to a pattern changes
what its buttons can do.

**In `cf test`.** `Runner::execute`
(`runtime/core/workloads/src/pattern_test/execution.rs`) is a third
implementation, with its own copies of `owner`, the role rule, the inputs, the
rules and the commit.

| What an event needs | Queue | Directory | `cf test` |
| --- | --- | --- | --- |
| Stored write by a writer, `PerSpace` or `PerUser` | yes | yes | yes |
| `PerUser` or `PerSession` write by a reader | no | exported verb with `AdmitsSender` | handler with `AdmitsSender` |
| An agent, a sender, a restricted session | no | exported verbs | senders only |
| Evidence, effects, new instances | no | yes; one new instance for each event | yes |
| Paired edits, branches, a system verb | no | yes | no |
| A call to another instance as the only change | yes | yes, not for branches or receivers with effects | "unsupported" |
| Several calls, a call and a write | yes | `unsupported` | "unsupported" |
| A call from a called handler | yes | `unsupported`, except for one call from a verb that is called from another space | "unsupported" |
| A called handler that uses a `PerSession` value | "Unbound provider session" | `unsupported` | "unsupported" |
| An instance on another server, a call into another space | no | yes | no |
| An event of a rule (`once`, `agent`), as creator or as the person | no | yes, needs a writer | yes, needs a writer |
| A row made by an unsettled event (`dependencies`) | yes | `invalid` | not needed |
| Edits of collaborative text (`EDIT`) | yes | no | own code |
| A handler whose result opens an instance (`opened_handlers`) | no | yes | no code for it |
| A refresh of a control (`is_refresh`) | its pages | its pages | no |
| An event formed under an earlier plan (`upgraded_plan`, which finds each argument by its name where both plans state names) | yes | yes | no |

**Roles.** `page_role` asks for `writer` before it runs a handler that is not an
exported verb, unless the handler only calls verbs and writes `PerSession` rows
(`only_calls`, labs#11113). `invoke_application`, `event_preparer`, `evaluate`,
`replay`, rules in `prepare`, and the test runner do the same for each verb
without a declared role. A handler runs in the browser alone if it reads and
writes only `PerSession` values. One that unfolds a list and looks at a stored
value goes to the server, where a reader gets "not found".
`m1-tracker/ui-handlers.ts` and `loom/main.tsx` in `patterns/` avoid this with
`AdmitsSender`.

**Inputs of a person.** `compose_inputs`, `bind_local_roles`,
`resolve_external_handles` and `Roots::attach` find homes, profiles, wishes and
referenced instances for the queue; `project_with`, `compose_projection` and
`project_handle` do for the directory, and `attach_root` (`application/root.rs`)
does for a called handler, though not for an agent or a branch.
`compose_handles` composes nothing in a rehearsal branch or for a front page. A
stored reference that cannot be read is marked unavailable. One in the argument
of an event still refuses the event.

**The front page.** `cf instantiate --root` stores a descriptor (`Installation`
in `exec_core/install.rs`). A row that an event adds to a shared list belongs to
the person who added it, shared state to the instance, a `PerUser` row to its
person, and a state row has the ID from `state_id`. In every other instance,
rows belong to `application::owner(instance, person, scope)`, and a state row
has the ID from `session_key`. Code in more than ten files asks `configured`.

## Target

The directory's implementation remains, because it lacks less. `Engine` only
delivers pages. `cf test` only supplies what surrounds an event.

```rust
/// An event and every call it makes in this space, as one commit.
fn run_event(&mut self, event: Admitted) -> Result<Prepared, Refused>;
struct Participant { installed: InstancePlan, inputs: Resolved, edits: Edits }
fn needed_role(scope: Scope, declared: Option<Role>) -> Option<Role>;
fn resolve(&self, reader: Reader, instance: SpaceId, cut: Cut) -> Resolved;
struct Resolved { world: World, depends_on: Dependencies, expires: Option<u64> }
/// Stored with an instance: whose rows are its rows.
enum RowOwner { Instance, Author }
```

- `needed_role` gives the role that one write needs, or none. `resolve` is the
  only place that finds the inputs of a person. An input that cannot be read is
  a marked value inside `World`, with its reason and label.
- `Cut` is the current state, a branch, or the state plus the running event.
  Nothing else distinguishes the callers of `resolve`.
- `run_event` returns calls into other spaces, for change 2 of plan 9.

## Changes

Tests are in `runtime/core/server/tests/`. Sizes are estimates. Pages keep the
present choice until 7, so each change leaves `main` working. 1 needs nothing, 2
to 4b are in order, 5 needs 2, 6 needs 4a and 5, 7 needs all of 2 to 6, 7 to 9
are in order, and 10 and 11 come later: 10 at the end, because no person notices
it, and 11 after a trial. Open pull requests that come first: labs#10959 before
2, labs#10985 before 4a, labs#11056 before 8.

**1. A role belongs to a write.** (+650/-250) `describe::verb_role` returns
`Option<Role>`, the declared role. `authorize_mount` and `verb_access` ask for
that role, or for `reader`; an event in a branch still needs the owner. Remove
`page_role` and `only_calls`; the test of labs#11113 stays green. The queue
commits only the events of writers. So `invocation` (`directory/engine.rs`)
sends an event to the directory whenever the session's role is below `writer`;
today it does so only if `page_role` is below `writer` too. In `prepare`, the
loop over the changed rows calls `needed_role` after its present check that a
`PerUser` row belongs to the person: nothing for `PerSession`, a reader for
`PerUser`, a writer for `PerSpace` and for a new instance. The result replaces
`required` in `check_sender_commit`. `replay`, `receive_call` and the test
runner call the same function. A write counts even if the value stays the same,
so that the answer does not depend on a hidden value. An event that changes no
row and sends nothing commits nothing.

Each write of a rule's event gets the same check, and rules also run after a
reader's act. A request that a reader's act causes is not sent until plan 6 has
its limit for each person. Cost is a limit, with the reason `budget`, and no
role. After that, the role follows from where the answer is written. The
reader's own write is stored either way. The `PerUser` rows of somebody who may
not write in the space get a limit of 1 MiB in each instance. It protects the
store of a space from people whom nobody can remove as writers. Above it the
write is refused with `limit`.

Two faults of people who may only send are repaired here. An instance that a
sender's event creates has a creator who may not write. Today none of its `once`
events is sent, and the next change of a member refuses them for good as
`creator-lost-access`. After this change only a write that needs more than the
creator's role stops such an event. The call then stays pending, and its event
is sent once the creator has the role. Second, a session whose own limit is the
role `sender` can call no verb, because `permits` in `session/chain.rs` asks for
the right to write. It asks for the role of the verb instead.

The rows that an event of the creator writes because of a visitor's event count
for nobody today (SHARE-25). A later pull request, separate from change 1,
counts them for the person whose event led to them, against the same limits as
that person's own rows: 64 rows and 256 KiB for each person, 1,024 rows and
2 MiB for all people of a space who may only send. An event of the creator that would exceed one is refused with
`budget`.

*Tests,* `engine_verb_routing.rs`: a reader unfolds a list whose handler reads a
stored row; their shared write is refused and names the space; an event that
names another person's `PerUser` row is refused; a reader changes a value that
an `agent` call reads, the value is stored and no run starts; a reader at the
limit does not stop another person; a `once` event of an instance that a sender
created waits, and is sent after its creator becomes a writer; a session with
the limit `sender` calls a verb that admits senders, and no other. *A person
notices:* unfolding and filtering work in a list that they may only read.

These pattern tests change. The other steps with `refused("role")` write shared
values or declare a role, and stay.

| Test in `patterns/` | Reader's step | After | Right for people |
| --- | --- | --- | --- |
| `examples/text-swapper` | `open`, `edit` | accepted | Yes. `swap` and saving stay refused. The pattern should hide "Save" for them |
| `examples/scoped-user-directory` | `rename` before joining | accepted, changes nothing | Yes, as for a writer |
| `system/fabrichat/room-actions` | `joinAsViewer` without a name | accepted, changes nothing | Yes, as for a writer. With a name it is refused |
| `showcase/iframe-*`, five tests | `start` after the start | accepted, changes nothing | Yes |
| `product/primitives/budget-vs-actual`, `spend-by-category` | `replaceSpend`, `replaceRows`, `setIncome` | `handler` | Yes: "Only the source can replace rows." |

Remove `AdmitsSender` from the handlers of `m1-tracker`, and from `hide` and
`unhide` in `loom`.

**2. Compare the implementations.** (+500) A test-only setting forces the
directory. `event_paths.rs` sends one case for each row of the first table
through both, and compares rows, receipt and frames. 3 to 5 repair what fails.

**3. Events that depend on earlier events.** (+250/-60) `invoke_application`
accepts `dependencies` and finds their rows in the receipts of the same session.
`is_refresh` works for every mounted page. Otherwise "Add" and "Rename" pressed
quickly would fail after 7.

**4a. Calls, on the server.** (+650/-450) Replace the branch for a single
`SendMember` in `prepare` by a loop over `Participant`s that share one amount of
fuel, as `Transaction::deliver` does. It accepts several calls, calls with
writes, calls from a called handler, branches, and receivers with effects or new
instances. An argument keeps its label, which the branch cannot pass on: it
refuses every argument that is not public. What a session states has the limit
of what it may read, if it has one (IDENT-26), and so is refused too. The label
of what chose the receiver goes with the call, whether that is the sender's own
reference or the private input of an instance that passes the verb on. Each
write of each receiver gets the check of 1, against the receiver's own readers.
This replaces the two checks in `prepare` that refuse a call with such a
receiver before it runs. *Tests,* `event_paths.rs`, `member_delivery.rs`: two
calls and a write commit together, also for an agent; a number that an agent
states arrives with its label; if the caller may not read one receiver, nothing
is committed; a call through a private reference commits if only its readers may
read what the receiver writes.

**4b. Calls and values of the tab.** (+300/-50) The browser adds the
`PerSession` values of the mounted instances that have a verb with the called
name. `session_key` contains the instance, so the event's format stays.
`SessionResult` states the instance for each value, and gets the rows of
`PerSession` lists, which it lacks today. A caller without a tab gets the
defaults, and the changed values end with the event. *A person notices, and a
test shows:* "Done" works in an embedded pattern, and in no other tab. The
branch `claude/child-session-state-66b773` comes first: it keeps the
`PerSession` state of a sub-pattern, and sends the values of the page along when
a button of the sub-pattern calls a handler of the page around it, in one
instance. What is left for this change are the values of the called instance,
the name of the instance in `SessionResult`, and the rows of `PerSession` lists.

**5. Collaborative text.** (+300/-100) `EDIT` becomes an `Input` of the
directory and uses `collaborative::durable::stage`. `collaborative_text.rs`
passes with the setting of 2.

**6. Cost.** (+350/-150) Open `LabelStore` once for each event. Record the
figures under [Cost](#cost) in the pull request. If one is missed, the same
change keeps the rows of an instance between events, as `Worlds` does.

**7. Remove the queue's implementation.** (+200/-2,700 with tests) All page
events go to the directory. Delete `invocation`, `calls_references`,
`BrowserBindings::evaluate`, `Transaction::deliver`, `event_preparer`, the event
part of `queue.rs` and `queue/worker.rs`, and the setting of 2. The writer's
position gets one owner: delete `take_newer_epoch` (in
`runtime/core/store/src/sequencer/mod.rs`), `take_ingress`
(`directory/engine.rs`, `queue/worker.rs`), `return_ingress`
(`directory/application/mod.rs`) and `refresh_admission` (`queue/worker.rs`).
Remove the compiler's error for `htmlToMarkdown` with a `PerSession` value
(`lower/function.rs`). Stop sending the rows of `reader_rows`
(`exec_core/seed.rs`) and `Demand::support` (`exec_core/demand.rs`) for the
browser's handlers. Both also give a page its first rows, the rows after a
reconnect and the rows that a changed row refers to. Delete each of them when no
page needs its rows for that any more. Such a row tells its reader whether a
private field has a value: the page opens while the row lacks the field, and is
refused once it has one. If a page still needs one of these rows, the field
counts as withheld in both cases.
*A person notices:* a page behaves the same after its
author adds a rule or an effect.

**8. One function for the inputs of events and pages.** (+800/-1,200) `resolve`
starts as `project_with` and `compose_projection`. Move handlers, rules, calls,
exports and the test runner first, then `exec_core/projection.rs`. Delete
`compose_inputs`, `bind_local_roles`, `attach_root` and `field_provider`.
*Tests:* a pattern with a profile, a wish and two referenced instances, one of
them not readable, shows the same values and the same gap in a page, a handler,
a rule and for an agent. *A person notices:* a button works although one of its
arguments names an instance that they cannot read.

**9. Parts of pages, files and branches.** (+300/-600) Move the callers in
`mounts.rs`, `compose.rs` and `directory/files.rs`, and remove the early return
of `compose_handles`. *A person notices:* a rehearsal and a front page show the
instances that they refer to.

**10. Later: the front page is an instance.** (+400/-1,000) It changes the
record of every home, so that an older server cannot open the space. The record
of an instance gets `RowOwner`: `Author` for a front page that exists, except
for its shared state, and `Instance` for every new instance, also with `--root`.
Only three functions read it: `owner`, the test whether a row belongs to an
instance, and the ID of a state row. Opening a space writes the record, moves
the owner, the imports and the first values from the descriptor to the instance
and deletes the descriptor, in one batch. No row is rewritten. Delete
`Installation`, `Selection` and `is_configured`. *Tests:* a space stored before
the change shows its author and a member the same rows of every scope; both add
and change a row; another instance of the same pattern shows none of them.

**11. Later: `cf test` uses the server's implementation.** (+700/-4,500) First a
trial: can `Live` open the store of a test? Nobody has tried it. Until this
change lands, each change that alters what a write or a role decides (1 here, 5
of plan 2) also changes `execution.rs`. `Runner` opens a `Live` on a temporary
store and sends events and subscriptions to it. What remains in `pattern_test/`
describes what surrounds a test, and decides nothing: the steps (`mod.rs`),
finding a control on the delivered page (`controls.rs`), the people and their
keys (`setup.rs`), the answers of services (`mock` in `effects.rs`) and the
clock, which the server takes in place of `now()`. Delete `execution.rs`,
`rules.rs`, `children.rs`, `memory.rs`, and what decides in `gesture.rs` and
`presence.rs`. *An author notices:* a test can press a control that calls
another instance.

**12. A reader can upload to their own draft.** (+200/-60) After change 1 a
person who may only read stores text in a `PerUser` field, and still no file:
`upload` in `directory/files.rs` asks for the role `writer`. The bytes alone
show nothing to anybody. The commit that stores the reference decides, with
`needed_role`. The upload needs the role of a reader, and counts for the person.
*To decide:* the limit for each person, because the 1 MiB of change 1 is less
than one photo, and what removes a file that no row names. A disk that fails
says "Upload is not permitted" today. It ends as a fault of the server, with the
cause in the server's log. *Tests,* `files.rs`: a reader adds a photo to a draft
and not to a shared list; a person without a role uploads nothing; the limit; a
full disk. T-EFFECT-20 asks for today's refusal and changes. *A person notices:*
a photo in a private draft. Depends on 1.

## Stored data and running clients

- Only 10 changes stored data: one record for each front page, which includes
  every home. An older server cannot open the space afterwards. Rehearse on a
  copy of a home (`docs/development/space-clone-rehearsal.md`).
- 4b changes `SessionResult`. A tab that was open before needs a reload to see
  tab values that a called pattern changed.

## Cost

- Both implementations hold the space's turn for the whole event, so waiting
  does not change. A press can get slower, because the directory opens
  `LabelStore` several times and loads rows again that the queue keeps.
- Figures, before 6 and 7: median and 95th percentile of the time
  (`CF_WORK_LOG`) and the processor time of a press, with 100 and 10,000 rows, 1
  and 20 open pages. The rows decoded must not grow with the list. 7 waits until
  both times are within 10% of the queue's.
- 11 waits until `cf test patterns/` takes at most 20% longer.

## Risks

- The comparison finds only the cases it has. Before 7, run every integration
  test of a page with the setting of 2.
- A handler runs before its role is known. It reads as the person who pressed,
  and the refusal carries the label of what decided the write.
- `Author` keeps a second way to find rows. No fourth function may read it.
- 11 assumes that a `Live` can open the store of a test. This is not tried.

## Specification

- `21`, SPACE-10: `writer` is needed for a write that the space shares, not for
  sending an event. `23`, SHARE-14, 22 and 23: a page's handler that is not
  exported needs its declared role, or none.
- `09`, CLIENT-52: a handler that writes only in the tab, but reads stored rows,
  may run on the server. CLIENT-54: the outcome has the values of called
  instances. `02`, LANG-144: remove the last sentence.
- `20`, CALL-8 and CALL-14: one outcome for an event with several calls, with
  the reason of the call that failed.
- CFC: no change. The checks of readers and writers stay in the kernel.
