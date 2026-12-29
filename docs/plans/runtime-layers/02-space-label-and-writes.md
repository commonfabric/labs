# Data of a space names its space, and a write keeps only its own limits

Somebody who joins the family can open what it copied elsewhere, and somebody
who leaves cannot. A person can add an item with a private price to a shared
list: the others see the item and, in place of the price, that something is not
shown to them. This carries out statements 1 to 4 of the guide.

**Assumes:**

- Decided by the owner: somebody who joins a space later may find out that
  something from another space, which they may not read, was written there, and
  not what ([Target](#target)).
- A field that declares no readers stores a private value, and the value keeps
  its limits (statement 3). If not, leave out change 5.
- What decides _whether_ or _where_ something is written must be readable by the
  readers of the field (statement 2). If not, its label has to change.
- Decided by the owner: a value whose readers are declared keeps only these when
  it leaves the space, and does not get `Space(here)`. So Dan still reads a copy
  of a private note after leaving the space that it came from
  ([plan 16](16-groups.md), decision 15).
- Decided by the owner, for 3b: an answer about membership from another server
  holds for one day.

## Today

Paths are in `runtime/core/`. **The empty label has two meanings.** At rest it
is class 0, in memory `LabelDictionary::public()`.

| Empty means the space | Empty means everyone |
| --- | --- |
| `cfc::resolve` (`exec/src/cfc/mod.rs`): `None => public` for a relation, field or existence without a declaration | constants of the plan, the clock |
| `World::my_role`, local case (`exec/src/runtime/membership.rs`) | a declared empty list, such as `MaxConfidentiality<T, readonly []>` |
| New instances: `first_rows` (`server/src/exec_core/composition/mod.rs`) and its copy in `directory/application/compose.rs` refuse any other label; `roles_with_references` (`application/inputs.rs`), through `LabelStore::is_public` | HTTP requests to an `everyone` service. `Request::of_page` and `Request::of_handler` (`exec/src/outbox/native.rs`) encode the payload. `LabelDictionary::may_send` (`kernel/src/denied.rs`) checks the request label for the person and the service |
| `target.existence != Default::default()` in `compose.rs` and `visible` in `directory/remote.rs` | `links::may_follow` (`kernel/src/links.rs`), which refuses every composed web address; component properties (`exec/src/cfc/sinks.rs`, `check_public` in `compiler/src/flow.rs`) |

**A value that leaves its space gets a list of people.** `members_label`
(`server/src/directory/views.rs`) makes one clause with every reader, or the
empty label if everyone may read. A copy keeps the list of that day.

**One label for all writes of an event** (`machine.rs` and `machine/state.rs` in
`exec/src/runtime/`, and the same in `reference/src/plan_exec/`). `use_label`
(reference: `use_read_label`) adds the label of every stored value that a
handler reads to the branch label, or refuses the read. `inspect` does so for
every value that is written, and charges for its bytes. `commit` joins all
labels into every write, and `admit` compares that with the field's ceiling,
which is empty without a declaration.

An event is stored as a whole or not at all. So if private data can make a write
or the run fail, the other writes show that it did not. The label of a value
counts too if something private decided it. Example: Ben may not read `cond`. A
view passes `note = cond ? anaPrivate : publicB` to a button. The handler
`carlOnly = note; counter = counter + 1` is refused in one case only, so the
counter would tell Ben what `cond` is.

## Target

```rust
// `SpaceReader` is no longer an atom.
pub enum Atom { User(String), Space([u8; 32]), /* … */ }
pub enum Membership { Reader, NotReader }   // no entry: not known
pub enum Access { Allowed, Refused(Denied), Unknown([u8; 32]) }
```

- `Clearance` holds `spaces: BTreeMap<[u8; 32], Membership>`. `Reader` satisfies
  `Space(S)`. `Unknown` names a space to ask about. If everyone may read S,
  every principal, and a request with none, is `Reader` of S. When that role is
  removed, copies elsewhere close too.
- `cfc::resolve` gives a place without a declaration the label `Space(here)`. A
  place that declares its readers gets only these. Whether the reader has a role
  in the space is checked for the session, beside the label
  ([plan 16](16-groups.md#who-gets-an-answer)). A declared empty list means
  everyone.
- **The short form at rest is the declaration.** A stored class says what the
  value adds to the label of its place; `declare` adds the rest at a read. A
  clause that the place already has is not stored, so a value that returns loses
  it.
- A write has two labels. The _value label_ is stored, and only a field that
  declares its readers can refuse it. The _control label_ covers whether and
  where, and has to fit the declared label of the place.
- **The label of a value joins the control label of every write of the event**
  if a field can refuse the value, unless the declarations of all sources show
  that it fits and it is stored without a further limit. The label of the stored
  value does not count for this exception. The value's label also joins if its
  size or content sets what the run costs. Passing it on costs a constant.
- **What decided a write fits a place if everybody who may read the place may
  read it too.** So `Space(A)` fits a place in B if each of its readers also
  reads A when the write is decided. Example: Ana and Ben share their orders
  and, in another space, a shopping list, and a rule of the list adds an item
  for each order. If Carl may read the list and not the orders, the rule's write
  is refused with this reason. Two declarations change that. If the label of the
  orders has a rule that releases them to the readers of the list (`PolicyOf`),
  the item is stored and Carl sees it. If the list has `AllowListingSkip` and
  the runtime chooses the key of the new row, the item is stored and Carl does
  not see it. The release of plan 3 does not help, because nobody presses. An
  item keeps `Space(Orders)` in its label. So if Carl later joins a list without
  either declaration, they read "Not shown to you" in its place. From that Carl
  learns that something from a space that they may not read was written there,
  and never what. An author who wants to hide this too declares the orders as a
  limit of the list. Then Carl reads "Not shown to you" with and without orders.
  Of these three declarations an author can write only `AllowListingSkip` today.
  The compiler accepts a release only to the readers of the space that the
  policy is in (`compiler/src/types/exchange.rs`), and no space as a limit in
  `Confidential`. Change 6 gives the other two a form in the language.

## Changes

**1. The atom in the kernel.** Add `Space`, `Membership` and the case in
`can_access`, and the case `Unknown` in `Access` (`kernel/src/denied.rs`), which
`check_read` and `may_send` (plan 6) return. With the memberships, `can_write`
lets `Space(T)` into a field declared for Ana if Ana reads T. Encode the atom in
`store/src/labels/codec.rs`, `protocol/src/payload/evidence.rs` and
`exec/src/remote/wire.rs` (not in the last one if change 10 of plan 9 has
landed). _Tests:_ kernel vectors for one clause, alternatives with a user, two
spaces, a missing answer. +350 −60. _Person:_ nothing, as in 2 and 3a.

**2. Data of a space carries the clause in memory.** `resolve` and `my_role` use
`Space(here)`. The clearance gets its membership from the role that the session
already has. Remove what passes `Atom::SpaceReader` on: `take_reader`,
`with_release_reader`, `policy_space`. Every check for the empty label (see the
table) asks one kernel function whether the label fits `Space(here)`. Plans 3
and 6 replace those checks, and change 3 of plan 14 replaces `may_follow`.
In `may_follow`, a typed address with the limit `Space(here)` leaves for whoever
may read this space. A web address that code composed stays refused until change
3 of plan 14, which lets it leave if its labels admit everyone. With this change
the labels say so for a value of a private space too. A constant of the plan
that is drawn for a row of this space gets `Space(here)` from the row. Its link
opens today, and goes on opening: for a constant, `may_follow` accepts that
limit until change 3 of plan 14.
`sender_may_read_row` keeps using the stored label alone, because the `sender`
role cannot read the space. Until
change 4, the callers of `members_label` replace `Space(here)` by the list of
people, also inside a clause with alternatives: `User(Ana) or Space(here)`
becomes Ana or one of the list. This change also removes the condition of
EFFECT-2 that an `everyone` service takes requests only from a space that
everybody may read (`SinkSpec::serves`). `may_send` still compares the label of
the value with everyone.

_Exported policies:_ `resolve` takes the space of the instance as an argument
that cannot be missing. `Space(here)` and the `PolicyRef.space` of an exported
policy (`PolicyOf`) both come from it, so `reference` and `records` in
`exec/src/cfc/exchange.rs` take a space in place of an `Option`. The rule of
such a policy for the readers of the space (`ExchangeRule::Reader`) asks the
membership in the clearance. Today two places set `policy_space`: `exec_core.rs`
on the server, from where `exec_core/composition` copies it, and `bind_space` in
`exchange.rs` for the browser. `bind_space` goes too. Nothing under
`server/src/directory` sets it. So on a space server a list with an exported
policy is refused to everybody, also to its owner and while it is empty.

_Views of the space itself:_ the rows of the members, the invitations and the
history leave with an empty label today (`server/src/directory/views.rs`). The
server states their label apart from them, in the description of the space
(`space_label`), and only the harness joins the two, in `readers::govern`. From
this change on, an empty label means everyone. So the server puts the label on
the rows themselves: `Space(here)`, or their readers if only some members may
read them, and `readers::govern` goes.

_Agents:_ a session with an empty read bound now reads only what everyone may
read. So the default profile (`harness/cf-harness/src/init.rs`) names its
person, and `within` (`server/src/session/chain.rs`) uses that person's
memberships: the agent reads what the person may read in the spaces of its
delegation. This needs labs#11075, which makes the default profile name its
person. Keep the rule of labs#11075 for a call to a verb: `write_bound` adds no
label if every clause that the conversation holds fits `Space(target)`, which it
asks from the kernel function of this change. So an agent that worked in Family
adds to Family's list as today, and the row has the label of its place. An agent
that also read another private space gets `User(person)` on what it writes.
Until change 5, only a field that declares this takes it, as after labs#11075.
Plan 3, change 5 and plan 6, change 6 replace the rule by the limits of what the
agent has read, and remove it.

_Tests:_ `exec/tests/execution/`: a constant and a declared empty list are
public, an undeclared field is not. A `fetch` with a stored text of a private
space still sends nothing to an `everyone` service. An agent with the default
profile that read only Family adds a row to Family's list, and Ben reads it.
After it reads a note in a private space, only its person reads what it writes
into another space. In `server/tests/`, a list whose titles have the type
`Confidential<string, readonly [PolicyOf<typeof directReleaseRules>]>`, with the
rule of `patterns/examples/cfc-exchange-rules/direct-release.tsx`: the owner
opens the page while the list is empty, adds a row and sees it. Another reader
of the space sees it too, and a person with the role `sender` does not. Compare
CPU for 1,000 rows (`server/tests/topics_scale.rs`). +380 −250. Depends on 1
and labs#11075.

**3a. Membership of any space on the same server.** `Live` answers `Unknown`
from the member table of that space, and a change of members evaluates the views
that asked. [Plan 16](16-groups.md) adds groups to the same lookup. Remove the
role leases, which nothing uses: only `bind_remote_membership` adds one, and
nothing calls it. That is `RoleLease`, `RoleCache`, `RoleCheck`, `Fence`,
`bind_remote_membership`, and their test in `d51_cross_server.rs`. Between
servers all stays as today: the list of people, and 15 seconds for exports
(`LEASE`, `consumer/images.rs`). _Tests:_ `server/tests/live_multi_space.rs`:
joining, leaving. +250 −650. Depends on 2.

**3b. Membership on another server** comes with plan 9, change 6, and after 4.
Add one question and one notice to the viewer's stream
(`server/src/peer_protocol/stream.rs`), and keep the answers on disk with the
time of the last confirmation. "Is a reader" holds until S's server reports a
change, and for at most one day, or what the deployment states. "Is not a
reader" is asked again at the next read. Without an answer the value reads
"Waiting for another server". A release or a change of members needs an answer
confirmed for that act. Then `members_label` and the `audience` of `ExportImage`
go. _Tests:_ `server/tests/peer_protocol/two_servers.rs`: the test of change 4,
a server that is away for less and for more than a day (test clock), a restart.
+400 −150.

**4. Values leave with the clause.** Every caller of `members_label` uses
`Space(S)` for a value from a place without a declaration, and adds nothing to
one whose readers are declared, except toward another server (3b). The
`audience` of `Exports` and `Foreign` goes. In `event/calls.rs`, `holds` and the
comparison for `returned` go. `added` is the one clause `Space(S)`, also for an
argument whose readers are declared, until change 6 of plan 3 uses the labels of
the arguments. _Tests:_ in `live_multi_space.rs`, with the place as a parameter:
Ana copies a value of Family to a shared page. Cem joins Family and reads the
copy; Dana leaves and does not. A page in Dana's Home that shows a note of
Family which only Dana may read, and stores a copy of it without a call, still
has the copy after that, and no longer the note. Copied back, the value is
ordinary. The same with Ana's agent, and with a Family that everyone may read
until that role is removed (`SinkSpec::serves` and `LabelDictionary::may_send`). _Person:_ the first sentence of
this plan. +250 −350. Depends on 3a.

**5a. The store takes a copy of any size.** `commit_batch`
(`server/src/directory/application/event.rs`) has no byte bound of its own, but
the store undoes a commit of more than 48 MiB of changed pages (`COMMIT_PAGES`,
`store/src/binding/mod.rs`), and the event is refused. A value over 512 bytes
lies once in `blobs` under its hash, so a copy adds 512 bytes and the hash. Two
things still grow with the text. The reference count lies in the row of the
bytes, and going from 1 to 2 writes them again (`store/src/log/arguments.rs`):
give it a table of its own. The text index is written in the same commit: repeat
a commit that passes the bound without it, and fill it in parts, as after an
upgrade (SEARCH-17). _Tests:_ `store/tests/sequencer.rs`: an event that copies
100 texts of 1 MiB, all of them stored before, into a searched field is stored,
and the search finds them. +250 −50. Depends on nothing.

**5b. A replaced value does not limit the other writes.** A handler that sets
the title and the private price of an existing item is refused with `policy`,
even with two constants. Adding a new item with both works. `commit` in both
copies of the machine joins the label of the old price (`previous_field_label`)
into every write of the event. That is not needed. `commit` also refuses each
write whose label does not fit the declared label of its field and row
(`readable_at`), so whoever sees that the price changed may know what decided
it. Change 1 of plan 13 stops the join for fields whose readers name the acting
person. Do the same for every other field, comparing with `readable_at`. A
collaborative `Text` keeps the join, because an edit tells how long the text
before it was. So a handler that writes a private `Text` again and a field that
others read stays refused. `live_admission` in `compiler/src/flow.rs` and
`verify/src/plan/derivations.rs` describe the same dependency, and keep it for
`Text` only. _Tests:_
`admission_observes_the_previous_label_of_another_overwritten_field` in
`exec/tests/execution/handler_admission.rs` expects the refusal today. It then
expects both writes, with constants and with typed values, in both orders, and
still a refusal if a private condition decides them. A form in the browser
changes the title and the price of an existing item. _Person:_ one "Save" for
both fields. +60 −30. Depends on change 1 of plan 13.

**5. A write keeps the label of its value.** In both copies of the machine:

- `use_label` and `inspect` add to the branch label only where a value decides:
  a condition, a lookup, a loop bound, an operand whose value can make an
  operation fail. Only there does `use_label` refuse, so Ben's "sort" no longer
  fails on Ana's row.
- Passing a value on, also into a store or a new record, charges a constant and
  adds nothing to `fuel_label`. For a stored field it is large enough that the
  fuel ends before the page bound (estimate: 128 units; measure it).
- `fuel_label` takes the label of a value if an amount depends on it: the bytes
  in `inspect` and `allocate`, the number of elements, the depth. An amount that
  the type fixes, as for a number, adds nothing.
- `stage` takes the control label from the branch, the row key, the reference
  and the row's existence, before the value becomes an operand (`Staged.label`).
  `create_row` takes the existence label before the fields.
- `commit` joins into every write, in every run: the branch label at the end of
  the run, which covers a later `throw`; `fuel_label`, whether or not a bound
  was reached; the labels of values that a field could refuse.
- `admit` checks the control label, and the value label only if the place
  declares its readers. Where a value is replaced, the control label may instead
  fit the label of the old value, which then joins it. `WritePolicy::ceiling`
  becomes an `Option`, also in the test runner (`execution.rs`, `effects.rs` in
  `workloads/src/pattern_test/`).

In `compiler/src/flow.rs` and `verify/src/plan/flows.rs`, a destination without
a declaration checks only `SinkBranch`, which includes the sources of amounts,
and `SinkDestination` (PLAN-76). The verifier records the writes whose sources
all declare fitting readers. The message for a refused write names the source
and what helps: "`draft` decides what this handler stores. Declare its release,
or store the result in a field whose readers may know it." Today the compiler
reports a private condition (D18), and says nothing about a text that is built
from a private value, although the server refuses both beside a public write.
With this change it reports both, because the length of the text sets an amount.

_Tests:_ `exec/tests/execution/handler_admission.rs`, then the four places. Ana
pushes a private price and a public name; Ben reads the name, and can sort and
remove. Ben receives the same for both values of a secret: the [example](#today)
from a button, a query and a stored field; a shared write under a private
condition, before a `throw`, or beside `note.repeat(n)` with a short and a long
`note`. `mine = draft` beside a shared write is stored if `draft` declares Ana.
If `secret` and `copied` both declare Ana, then beside `turns = turns + 1` in a
public field `copied = secret` is stored, and until this change refused.
`copied = secret + "!"` stays refused, also in a loop over rows, and so does
`if (copied === "zzz") copied = "y"`. The compiler names the cause of both. A
query that does not read the price stays on the index
(`exec/src/eval/indexed.rs`) with 0, 1 and 100 private prices. In a shared field
whose readers name the acting person, a private note of Ana's decides that
something is written: refused if the field has Ben's value or none, and stored
if it has Ana's. With `PerUser` it is stored in each case. A value without a
name, from before change 1 of plan 13, counts as one that every reader of the
space could read: refused in a shared space, and stored in a Home, which only
its owner reads (`toggleTask` of Home on an old row). An event whose text
only Ana may read replaces Ben's value there: stored, and until this change
refused. In `live_multi_space.rs`, the rule that follows the orders, before and
after Carl joins the list.

_Before building it:_ find out who can read the spaces with private lists that
are not a Home, such as those of the two inbox patterns of CFS. If somebody
besides the owner can, a press that changes a row from before change 1 of plan
13 would be refused there. Tell the owner of the project first, together with a
way to give those rows the name of whoever they belong to.

_Person:_ the private price. +500 −250. Depends on 2,
3a, 5a, 5b, change 5 of plan 1 and change 1 of plan 4. Merge on the same day as
plan 3, change 5: until then a button stores a private value that it passes on
without its limits. Change 3 of plan 4 follows.

**6. An author can name the readers of another space.** `MembersOf<"orders">`
stands in `Confidential` for "whoever may read the space of `orders`", an input
that refers to an instance there. In a rule of `PolicyOf` it stands for the
people to whom the rule releases. These are the two missing declarations of the
[example](#target). Until they exist, the rule of the shopping list has only one
way out, `AllowListingSkip`. [Plan 16](16-groups.md#open) uses the same form
with a role, `MembersOf<"family", "writer">`. _Where:_
`compiler/src/types/annotations.rs`, which gives the atom `Space(S)` of the
input, `compiler/src/types/exchange.rs`, and the check of rules in the verifier.
The refusal of the rule names both declarations. _Tests,_ in the four places:
the example with Carl, once without a declaration and once with each of the
three. _Person:_ an item for each order, in a list that more people read. +450
−40. Depends on 4 and 5.

## Later

When a real pattern meets the refusal of `x = condition ? next : x` under a
private `condition`, and at the latest with change 10 of plan 13, whose notice
names this form: let a conditional expression add the label of the condition to
its result, and not to the branch label. This holds if each arm only passes on a
constant or a stored value. Otherwise an amount can depend on the condition.

## Stored data and running clients

Class 0 means the label of the place, so stored rows need nothing. Opening a
store moves the reference counts once (5a). A copy of a store under another
space identifier (clone, branch, restore) changes who may read: whoever copies
accepts that, or writes `Space(S)` into every such row. The update gate treats a
pattern update that removes the space from a field's declared label as a release
of all its values. Copies that list people keep it. Open pages need a reload
after changes 2 and 4, and two servers that exchange data both need 3b.

## Risks

- **A place that still means "the space" uses `public()`,** and the value is
  open to everyone when it leaves. In change 2, rename it to `everyone()`, read
  each use, and test with an outsider.
- **Programs that change 5 refuses,** on every branch alike, as today. A handler
  - builds, compares or measures a text or list from a private value and writes
    anything that others read: `title = note.trim()`, or `note = note.trim()`
    beside `edited = true`;
  - writes a shared field under a private condition ([Later](#later));
  - stores a private value from an undeclared field in a field that declares its
    readers, beside a shared write, as from an edit form filled with a private
    note, until the form field is declared.
- **An event with too large arguments is rejected before the handler runs**
  (`event-bytes`). Once arguments carry limits, this would show the size of a
  private one. Plan 3, change 5 withholds an oversized private argument in its
  place.

## Specification

In XSPACE-65, an answer holds for the stated time, and only an act needs a fresh
one. XSPACE-68 names the clause and not a list. PLAN-76, PLAN-80 and PLAN-87
change with change 5, and CORE-73 (fuel) with its constant charge. STORE-76 and
STORE-83 change with 5a. D12, LABEL-31 and PLAN-40 stay.

CFC §8.12.5 gets the two labels of a write from
[specs#173](https://github.com/commonfabric/specs/pull/173), which is open.
Change 5 follows it in these points too:

- An integrity floor, `maxConfidentiality` and a check of an opaque value can
  refuse a value, so they count like a declaration of readers. They do not count
  for a value that is passed on unchanged from a source with the same or a
  stricter limit.
- A private reason to write a field that names the acting person has to fit
  without that person's clause, unless the value there is their own. In a part
  of the store that each person has for themselves, it fits.
- A private reason to add a row fits a collection that hides rows only if the
  runtime chooses the row's key. Otherwise somebody who writes the same key
  learns that there is one.

It does not say yet that `Space(A)` can fit `Space(B)` through their members
([Target](#target)). §18.4.5 states how long a membership answer holds.
