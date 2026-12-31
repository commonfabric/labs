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
  4b refuses it.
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
| Evidence, effects, new instances | no | yes | yes |
| Paired edits, branches, a system verb | no | yes | no |
| Calls to instances of the space, also with writes and from a called handler | yes | yes, not on a branch, from a response or to an instance that the event creates | "unsupported" |
| A called handler that uses a `PerSession` value | "Unbound provider session" | `unsupported` | "unsupported" |
| An instance on another server, a call into another space | no | yes | no |
| An event of a rule (`once`, `agent`), as creator or as the person | no | yes, needs a writer | yes, needs a writer |
| A row made by an unsettled event (`dependencies`) | yes | a press on a page outside a branch, excluding control refreshes | not needed |
| Edits of collaborative text (`EDIT`) | yes | yes | own code |
| A handler whose result opens an instance (`opened_handlers`) | no | yes | no code for it |
| A refresh of a control (`is_refresh`) | its pages | every mounted page | no |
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
in `exec_core/install.rs`). A new shared row belongs to the instance,
a `PerUser` row to its person, and a state row has the ID from `state_id`.
In every other instance,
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
present choice until 7, so each change leaves `main` working. 1, 4c, 4e and 6 need
nothing, 4d needs a ruling in `commonfabric/specs`, 4b needs 2, 7 needs 2, 4b and
6, 11 comes directly after 7 if its trial succeeds, 8 and 9 follow in order, and
10 comes at the end, because no person notices it. Open pull requests that come
first: labs#10959 before 2, labs#11056 before 8.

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
reader's act. For a press or a call, a request needs both the role for the
act and the role for the possible writes of the handler that receives the
answer, including its declared role. A rule has its own allowance. The
limits of plan 6 apply separately. A request over its limit is refused with
`budget`. The reader's own write is stored either way.

The `PerUser` rows of somebody who may not write in the space get a limit of
1 MiB in each instance. It protects the store of a space from people whom
nobody can remove as writers. Above it the write is refused with `limit`.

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
through both, and compares rows, receipt and frames. 4 repairs what fails.

**4b. Calls and values of the tab.** (+150/-50) A verb that a handler calls in
the same space reads and writes the `PerSession` values of the calling tab, and
`SessionResult` names the instance of each value. A caller without a tab gets the
defaults, and the changed values end with the event. The server refuses a call as
unavailable if the tab holds a value that the verb reads and that did not arrive.
Three parts are left. `SessionResult` gets the rows of `PerSession` lists, which
it lacks today. The values reach every receiver of an event with several calls,
which 4a allows. The rule in `exec/src/across/page.rs` that lets a handler clear a
draft together with its call changes with 4a too: it depends on the refusal of a
call that a called verb makes. *A person notices, and a test shows:* a button on a
page empties the unsent list of an instance that the page embeds, in this tab and
in no other. The branch `claude/child-session-state-66b773` keeps the `PerSession`
state of a sub-pattern, and sends the values of the page along when a button of
the sub-pattern calls a handler of the page around it, in one instance.

**4c. Calls on a branch.** (+250/-100) A merge sends the events of the branch
again. `merge_branch_event` lends only the store to each of them, and a call needs
the live space to find and to run its receiver. So the merge becomes a loop over
steps, and `Live` runs each step as it runs an event of a page. Then `deliver`
accepts a call on a branch, with the versions that the branch has. The queue never
took an event of a branch, so 7 does not wait for this. *Tests:* an event on a
branch calls two instances and writes a row, the space shows none of it before the
merge and all of it after; if a receiver refuses in the merge, the merge names the
event and keeps nothing of it.

**4d. What a failed call shows.** (+250/-30) If a called verb fails, nothing of
the event is stored. So everybody who may read a row that the caller writes in the
same event learns that the call failed, even if it failed because of data that
they may not read. Inside one handler this cannot happen: `Machine::commit` checks
each write against everything that the handler read. Between the handlers of one
event nothing checks it, on the queue and on the directory. Check each write,
request and new instance of the event against what its other handlers read too.
This decides something about labels, so a pull request in `commonfabric/specs`
comes first. *Tests:* a page changes a public count and calls a verb that throws
if a private number is large; the event is refused for each number, and it commits
if only the readers of the number may read the count.

**4e. Calls to a new instance.** (+200/-20) An event can create an instance but
cannot call it, because the store has it only after the commit. Load such an
instance from its staged creation, so that `const slip = Slip({}); slip.note({
text })` works in one handler.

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

**11. `cf test` uses the server's implementation.** (+700/-4,500) It moves as a
whole, once there is one implementation on the server. First a trial: can `Live`
open the store of a test? Nobody has tried it. Until this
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

## Stored data and running clients

- Only 10 changes stored data: one record for each front page, which includes
  every home. An older server cannot open the space afterwards. Rehearse on a
  copy of a home (`docs/development/space-clone-rehearsal.md`).
- 4b changes `SessionResult`. The named feature `called-values` keeps the new
  form from a tab that was open before. Such a tab works on, and needs a reload
  to see tab values that a called pattern changed.

## Cost

- Both implementations hold the space's turn for the whole event, so waiting
  does not change. A press can get slower, because the directory opens
  `LabelStore` several times and loads rows again that the queue keeps.
- Figures, before 6 and 7: median and 95th percentile of the time
  (`CF_WORK_LOG`) and the processor time of a press, with 100 and 10,000 rows, 1
  and 20 open pages. The rows decoded must not grow with the list. 7 waits until
  both times are within 10% of the queue's.
- 11 records the time of `cf test patterns/` before and after. If the tests get
  slower, the pull request says which part of the server's path costs it, because
  each press on a page pays the same.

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
