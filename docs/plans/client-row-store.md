# Keep the rows in the browser, in one SQLite store

The browser gets one store for the rows that it was sent. The store is SQLite
with the tables of the server, first in memory and then also on disk. Views and
presses read it with the evaluator that the server uses. A page then shows the
result of a press at once wherever its rows are there, opens from the saved rows
after a reload, and goes on without a connection.

[Client replica](../specs/compiled-row-runtime/30-client-replica.md) (module 30)
specifies the store. This plan says in which order it is built, what each change
touches, and how we know that it works. It includes step 5, "Long lists", of
[Show a change before the server answers](show-changes-at-once.md).

The changes are numbered R1.1, R1.2 and so on. A number without the R is a
change of the [runtime layers plans](runtime-layers/README.md).

## What a person sees

| After | What changes for a person |
| --- | --- |
| R2 | More buttons show their result at once, also on pages with links, titles, pictures and values from other spaces. Going back to a page that was open a moment ago shows it at once |
| R3 | Nothing new by itself. Pages with several lists and embedded patterns use less data, and two views of the same rows always agree |
| R4 | After a reload or a restart of the browser, a page that was open before appears at once, with its drafts and with presses that have no answer yet |
| R5 | A press that changes another instance shows its result at once in both |
| R6 | The same for long lists, such as Topics and chats. Scrolling a little does not wait |
| R7 | Choices, filters and lists of one tab work in every handler and view, as other data does |
| R8 | A new card, topic or chat opens at once, and the person can type in it before the server has answered |
| R9 | The app opens without a connection, shows what it has, and sends the queued actions later |

## Where the work stands

A press waits for the server mostly because a view that it changes comes finished.
146 entries of `patterns/` draw a page, and the pages have 1,051 controls. 1,000
of the controls change something that a view of their page reads. For 538 of these
the browser can compute every view that changes, and for 175 it can compute some.
`server/examples/count_pages.rs` counts this.

The table says for how many of the 1,000 controls the browser could compute
every view that changes. It does not say whether the browser can also run the
handler, which the [paired run](#the-paired-run) shows. Each line includes the
ones above it. It assumes that the person may read the rows and that the lists
are short. The count treats each entry as the first page of its space. For 151
of the controls the author wrote what the page shows until the answer
(`data-pending-*`). These have a column of their own, because the page shows the
author's text and not the result.

| The browser can also compute | Controls, of 849 | With a preview, of 151 |
| --- | ---: | ---: |
| What it computes now | 448 | 90 |
| Every view that needs only rows and looked-up values | 510 | 94 |
| Views with other instances (R5) | 692 | 137 |

The [paired run](#the-paired-run) repeats the tests of the patterns in browser
pages on a server. It reaches 932 presses:

| What the page shows before the answer | Presses |
| --- | ---: |
| Everything that the answer changes | 515 |
| A part of it | 48 |
| Nothing | 302 |
| The answer changes nothing on the page either | 67 |
| Something that the answer then changes | 0 |

For the 350 presses with a missing part it names what the browser lacked:

| Missing | Presses |
| --- | ---: |
| A view that comes finished | 151 |
| Inputs of the handler | 41 |
| Work that only the server does | 124 |
| Rows or labels | 34 |

36 of the 41 presses without an input of the handler come from tests that give the
pattern a profile as an input. The server then keeps the state row of each person,
because it checks a given reference at each read (`gives_values` in `inputs.rs`).
In use, these patterns take the profile from Home, so this does not happen. In the
other cases the input refers to a row of a long list, which R2.4 and R3.2 change,
the person or the display may not read the whole row, or several people edit a text
in it.

What exists and what this plan replaces:

| Part | Today | After this plan |
| --- | --- | --- |
| Confirmed rows in the browser | A copy for each subscription, in maps (`Snapshot` in `exec/src/client/mod.rs`) | One row in one table, used by all subscriptions |
| Which lists the browser has whole | Decided for each view when the page opens (`Holds::new` in `server/src/exec_core/holds.rs`) | A record for each list or part of a list |
| Rows for predicted presses | Two mechanisms: held lists, and the rows of `prediction_rows` in `demand.rs` | One: the rows in the store |
| Values of one tab | Their own overlay, messages, limits and recovery (CLIENT-53, 54 and 142 to 144) | Rows in the same tables, with the tab as their partition |
| Rows after a reload | None | Read from disk |
| Events after a reload | The shell keeps none. Only the demo page saves text edits and sends them again, and it does not show them (`PendingEventsStore`) | Sent again and shown at once |

Paths under `exec/`, `server/`, `store/`, `abi/`, `wasm/` and `workloads/` are in
`runtime/core/`. Paths under `client/` and `shell/` are in `runtime/`.

## Rulings that this plan follows

The owner ruled on these on December 31, 2026. The
[proposed specification](https://github.com/commonfabric/specs/pull/143) states
them in §8.17.7 and §8.17.8.

1. **A client keeps what it was sent** until the label of a row expires, the
   client learns that access ended, the person signs out, or the delegation of
   the device ends. The server does not confirm the rows again, and a policy does
   not ask whether a client may keep them. Data that needs a stricter rule stays
   on the server or gets an earlier expiry.
2. **The browser copy needs no encryption** of its own.
3. **Unsent actions stay** when access ends, and go when the person signs out.
4. **The browser may compute a view from a looked-up value** that the server sent
   it. The server does the lookup. The person needs the authority to read the
   value itself. The value carries its own labels and those of the reference and
   of the inputs that chose it. The browser never does the lookup again.

Two earlier decisions of the owner also apply. In a long list some rows may show
a result at once while others wait
([Decisions](show-changes-at-once.md#decisions)). The size limit of the browser
module may rise for SQLite.

## Design

### The rule for a missing row

The browser accepts every request that the server accepts. The evaluator is the
same one, with the same operators. There are two reasons to wait: an input is not
in the store, or the work is of the kind that only the server does. A shape of a
view or a handler is never a reason.

The core decides in this order. The plan says whether a handler does work that only
the server does. Such a handler is never predicted, also if all its rows are in the
store. For every other handler and for each view, a read of the evaluator has one
of two results: the rows, or the name of the part of a list that is missing. A view
with a missing input keeps what the server last sent for it. A handler with a
missing input is not predicted. In both cases without a prediction the event is
sent (CLIENT-50).

Only the server does these: a lookup in another space, a search, a model call, a
random number, a new space, the check of a reviewed control, and the check of who
wrote or approved a value. The browser never gets the evidence for these two
checks. For a view, the result of a lookup, a search or a call is one more input
(ruling 4).

### Tables

One database for each pair of a reader and a deployment (REPLICA-1), with these
tables:

| Table | Content |
| --- | --- |
| One table for each relation of a pattern in a space | The rows, with the columns and indexes that `store/src/schema/plan.rs` creates on the server. The table name includes a local number for the space, because two spaces can run different versions of a pattern |
| `ranges` | What is complete: space, owner, partition, relation, index, the equal values of the index, first and last key, and the position up to which the rows are current. A whole list is a range without ends |
| `range_rows` | Which rows a range accounts for, and the place of each in the range. A row goes when the last range that has it goes |
| `outputs` | Views that the server finished, with their rows in order |
| `lookups` | Looked-up values, with their labels and the position of their inputs |
| `labels`, `plans`, `meta` | As REPLICA-4 says |
| `events` | Events without an answer (from R4) |

`ranges` and `range_rows` take the place of `holds` and `held_by` in REPLICA-4,
`outputs` that of `held_output`, and rows with a tab partition that of
`session_rows`. R3.3 changes REPLICA-4, 16, 40, 43 and 55 with the code. A _hold_
stays what a subscription asks for. A _range_ is what the browser has. Several
holds can use one range.

A row has one form in its table, whichever subscription it came with:

- It has all its fields. The server sends a row only if the person and the display
  may read each of them (CLIENT-49). Where the server sends one field of a row
  today, as for some editors, that field stays part of the finished view.
- It has no version and no order key of the server, because both count writes that
  the person may not know about (LABEL-81). It has the position of the message that
  brought it, which the browser knows anyway. The later position wins, where
  REPLICA-55 compares versions now.
- Its place in a list without a sort order belongs to the range. A message says
  which row comes before, and the browser makes the place from that.
- Each index of the server starts with the visibility class of the row. The server
  does not send it. The browser computes it from the labels with the function of
  the server, also for a row that a press adds.

The scope of a row is in the columns `part` and `owner`, as on the server. A row
of the space has partition 0 and the instance as its owner. A row of a person has
the person's partition. A row of a tab gets a partition for tabs, with an owner
made from the tab and the instance.

### Presses that wait for an answer

The rows on the page are the confirmed rows with the writes of the waiting
presses. The store in memory holds exactly this state:

1. The confirmed rows are committed.
2. The writes of the waiting presses are in one open savepoint above them.
3. When a frame arrives, the core rolls the savepoint back, applies the frame,
   commits, opens a new savepoint, and runs the presses that still wait again
   (CLIENT-45).
4. A change that only the tab makes, such as typing in a draft, is committed at
   once if no press waits. Otherwise it goes into the same queue and is run again
   in its place. A person can press "Send", which empties the draft, and type the
   next message before the answer. The new text then stays, whatever the answer is
   (CLIENT-54).

Every view and every handler then reads one set of tables with the ordinary
indexes. No code merges an overlay into a window, a count or a seek.

A view inside a trusted surface shows confirmed rows only (CLIENT-51). The core
computes these views after it has rolled the savepoint back, on the confirmed rows
with only the tab's own changes, and keeps the result. It does so again when a
value expires, a period ends or the tab changes a value that they read, because no
frame announces these.

The database on disk gets only confirmed rows (REPLICA-7).

### Two databases

| | In memory | On disk |
| --- | --- | --- |
| Where | In the worker of each tab, beside the core | In a second worker. One tab at a time has it, decided by a browser lock (REPLICA-49) |
| Content | The rows of the open pages and the waiting presses | All ranges within the budget, and the events |
| Used for | Every view and every press | Opening a page, and starting the app |
| Waits | None | Nothing on the page waits for a write (REPLICA-51). Only the sending of an event waits until it is saved |

The second worker keeps a slow write away from the core, because the file
interface that SQLite needs is synchronous. Both workers load the same compiled
module.

For each applied message the core makes a _change set_ of the rows, ranges and
labels that changed. It states labels by their content and not by the number that
the session gave them, so another tab can apply it, and applying it twice does no
harm.

### Decoded rows

A row in SQLite is encoded. The evaluator reads decoded rows. The server has the
same problem and keeps small relations decoded in memory while it seeks in SQLite
for large ones (`Source` in `exec/src/eval/indexed.rs`). The browser does the
same, and keeps lists of up to 256 rows decoded. That is the number of rows that
the server keeps for a page (`PageRows` in `server/src/exec_core/world.rs`). A
decoded row is dropped when its row changes.

### What was measured

SQLite 3.46.0 was compiled to WebAssembly with a table like that of a pattern
with four fields and four indexes, and run in Deno on a laptop. Times are medians
in milliseconds, without the decoding of rows and the evaluator.

| Rows | Insert all | Press: edit, read a window of 50, undo | Read a window of 50 | Read all rows | Memory |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 50 | 1.8 | 0.10 | 0.06 | 0.06 | 0.1 MB |
| 1,000 | 5.3 | 0.12 | 0.06 | 1.5 | 0.5 MB |
| 10,000 | 159 | 0.50 | 0.07 | 40 | 3.7 MB |
| 50,000 | 704 | 3.7 | 0.07 | 190 | 18 MB |

The press also counts the rows with one value through an index, which is the part
that grows. The window does not grow. Reading a whole list on every press is too
slow from some thousand rows on, so a long list needs ranges (R6).

Optimized for size, SQLite adds 270,649 bytes with gzip. The module has 675,910
today, so both together stay below the limit of 1,048,576.

## The changes

"Done when" states what has to be true to merge. Every change also has to pass
the [paired run](#the-paired-run) of R1.4 as soon as that exists.

### R1. Groundwork

These do not depend on each other.

| Change | Content | Where | Done when |
| --- | --- | --- | --- |
| R1.1 | The `SPEC-PENDING` marker in `holds.rs` goes, and the links to specs#143 become section numbers. Module 30 states the rulings already | `server/src/exec_core/holds.rs`, `docs/specs/compiled-row-runtime/{08,30}`, `tasks/spec-snapshot.json` | specs#143 is merged |
| R1.2 | A lifetime in a label works | See below | A value with a lifetime of one minute is gone from the server's answers and from an open page after one minute |
| R1.3 | `rusqlite` 0.44 on the server | `store/Cargo.toml`, `Cargo.lock` | The store tests pass, a store written by the earlier version opens, and the server benchmarks stay within 5% |
| R1.4 | The count and the paired run. Built | `server/examples/count_pages.rs`, `server/src/exec_core/facts.rs`, `workloads/tests/paired-run/`, `workloads/src/pattern_test/fixture.rs` | The paired run is a test in CI and writes its numbers. The count writes its table |

**R1.2.** An author can say that a value lives for a number of seconds. CFC
§4.1.2 converts this to an absolute time when the label is made. The kernel has
the atom (`Atom::Ttl`), refuses every read of it, and nothing converts it, so a
value with a lifetime cannot be read at all. The change:

- `cfcAtom.ttl(seconds)` beside `expires(timestamp)` in `base/api/cfc.ts`, the
  static types, and the compiler.
- A stored field gets `Expires(now + seconds)` when a commit writes it, with the
  time of the event.
- A computed view gets it when it is evaluated. While a page is connected, the
  server sends a later time before half of the lifetime has passed. Without a
  connection the value goes at its time.
- The browser drops an expired row or value at its time, also while the page is
  open and also without a connection. `RowIndex::expire` in
  `exec/src/client/image.rs` does it for whole rows today, on the next paint. A
  single field that expires needs code of its own. The host sets a timer for the
  earliest time.
- `Worlds::collection` in `server/src/exec_core/world.rs` decides by the number of
  rows whether a page can get a list. It then counts the live rows only.
- The kernel refuses a label that offers an expiry as one alternative among others
  (`InvalidExpiryClause` in `kernel/src/factored.rs`). The compiler reports a
  lifetime in such a place as an error, with the line.

This is the means for "stricter data" of ruling 1, so it comes first.

**R1.3.** `rusqlite` supports `wasm32-unknown-unknown` from 0.38 on, through
`sqlite-wasm-rs`. It needs neither `wasm-bindgen` nor Emscripten. The server uses
0.32.1 with SQLite 3.46.0. One version for both keeps one set of SQL. A pool of
file handles in the browser needs SQLite 3.54 or later, because earlier ones have
a locking error that can damage the file. On macOS and Linux,
`store/src/binding/probe.c` stops the build at any version but 3.46.0, because it
reads the start of an internal structure of SQLite. That structure has to be
compared with the new version first. The browser does not use this file. Read
[Dependencies](../development/DEPENDENCIES.md) for the procedure.

**R1.4.** The count writes the first table under
[Where the work stands](#where-the-work-stands), and the paired run the other two.

#### The paired run

The tests of the patterns press the controls of their pages. `cf test` runs them
on the server's evaluator alone (`workloads/src/pattern_test/`), so it does not see
what the browser draws before the answer. The paired run (`workloads/tests/paired-run/`)
starts a server with a space for each test and repeats the steps on it. Each person
of the test has pages with the browser's core and its renderer. For each press it
compares:

1. the page before the press,
2. the page that the core shows before the answer,
3. the page after the answer.

An element with something that is on neither the first nor the third page is a
wrong prediction and fails the test. This is T-REPLICA-4 for real pages, and it
finds a wrong prediction that no written test expects.

The evaluator of `cf test` runs beside the server with the same steps, because a
step can name a row by an expression over the state. The server gives a new row an
identifier of its own. Its answer lists the new rows, and the paired run matches
them to those of the evaluator.

It leaves out 258 steps and says why for each. Some steps cannot be reached
because of an earlier one. It cannot repeat these steps itself:

- A reviewed action that the test describes by its contract and not by a control.
- Time that the test lets pass, and answers that it invents for the server.
- A press that the test expects to be refused.
- A step after one of these that needs what it would have made.
- A press whose page differs from the answer, if the second changed between them and
  the pattern uses the time. The page and the server each read their own clock.

It repeats a call of a verb that has the number of a handler over another session,
because the page reads that number as the handler. Such a call lacks the values of
the page's tab. A failure of the server, of a page or of a connection fails the
test.

### R2. More views computed in the browser

These changes work on the present code, need no SQLite, and stay in use after R3.

| Change | Content | Where | Done when |
| --- | --- | --- | --- |
| R2.1 | Decide for each view, not for the page. Built | `server/src/exec_core/holds.rs`, `demand.rs` | A list beside a link, a reviewed control or an embedded frame changes before the answer |
| R2.2 | Links, titles and text fields in the browser. Built | `holds.rs`, `links.rs`, `exec/src/client/{views,projected}.rs`, `abi/src/browser/` | A press on a page with links shows its result at once |
| R2.3 | Looked-up values as inputs of views. Built | `server/src/exec_core/{holds,projection}.rs`, `server/src/directory/application/`, `exec/src/client/lookups.rs`, `abi/src/browser/` | A list that mixes own rows with names from Home shows a press at once |
| R2.4 | Relative places, then longer lists | `holds.rs`, `exec_core.rs`, `abi/src/browser/`, `exec/src/client/` | Removing one row sends one row. 1,000 rows and 512 KiB for a page. The first message stays below that of the finished page, or the list is not held |
| R2.5 | Keep the last pages open | `shell/src/row/{navigation,pattern-history,entry}.ts`, `client/src/host/row-client-host.ts` | Going back shows the page within one frame of the screen, with its scroll position |
| R2.6 | Presses of an instance that got its inputs when it was made. Built | `server/src/exec_core/{install,holds}.rs` | A counter that was made with a value shows a press at once |
| R2.7 | Send the inputs of a handler that no view needs. Built | `server/src/exec_core/holds.rs`, `exec/src/client/{views,mod}.rs` | A button that saves a draft shows the result at once, also if no view reads the saved row |
| R2.8 | Rows for pages that the directory evaluates. Built | `server/src/directory/application/`, `server/src/exec_core/holds.rs` | A list on a page with embedded instances changes before the answer |
| R2.9 | Writes to fields that limit their readers. Built | `verify/src/prediction.rs` | A note that only its owner may read shows at once when the owner writes it |
| R2.12 | Views that show a pattern with values of their own. Built | `server/src/exec_core/holds.rs`, `server/src/directory/application/bindings.rs`, `exec/src/render/composition.rs`, `client/src/render/renderer.ts` | A list whose items are drawn by another pattern shows a press at once |
| R2.13 | Lists that each person has for themselves. Built | `verify/src/prediction.rs`, `server/src/exec_core/{holds,world}.rs`, `exec/src/client/views.rs` | A person's own list of favorites shows a press at once |
| R2.11 | Looked-up values as inputs of handlers. Built | `verify/src/prediction.rs`, `server/src/exec_core/holds.rs`, `exec/src/client/{mod,tab_lists}.rs` | A comment that the press adds under the person's own profile shows at once |
| R2.10 | Files in the browser. Built | `server/src/exec_core/holds.rs`, `server/src/directory/{files,application/subscription}.rs`, `client/src/render/files.ts` | A list with pictures of people shows a press at once |

**R2.1.** A page starts from finished views if `finished` in `demand.rs` finds a
reason for it. `Holds::new` then decides for each view whether its rows go
instead. A view stays finished if no press that the browser can predict changes
it, or if this view needs something that the browser does not have:

| Condition | What stays finished |
| --- | --- |
| A file | The view that gives it to a guest. On a page of a version that cannot name a file in a request, every view that has one |
| A reviewed control or a trusted surface | The view that has it |
| Embedded patterns | The view that shows the pattern, if the server draws it, a value chooses it or the page is of a version that does not learn which views it computes |
| Embedded instances and member interfaces | The view that shows the instance. 12.5 removes most of this |
| Answers to requests | The view that reads the answer |
| Shared text and its editors | The view with the editor |
| Rows that refer to other rows | The views that read these rows, until R3.2 |

A view that needs nothing but rows can also stay a window, because no press that
the browser can predict changes it, or because its rows refer to other rows.

One rule still reaches further than its reason. If a template has a reviewed
control, the browser draws the whole template from what the server confirmed
(`Node::restore` in `exec/src/render/mod.rs`), with the lists in it. Only the
surface that the person signs needs that. This narrows with R3.5, which touches
the same place.

**A refused link.** A row can reach the browser through one view while another view
on the page has a link that the server refused to make from the same row. The
person and the display may read every field of the row, or it is not sent. What the
server refused is to lead the person to the address, and the finished view has no
link (CLIENT-110).

The same holds for taking rows back: one missing list turns only the views that
read it into finished views. Which views are sent as rows follows only from the
plan, the stored labels and the number and size of rows that the person may read
([What may reach the page](show-changes-at-once.md#what-may-reach-the-page)).

**R2.2.** The kernel runs in the browser already and checks values that the last
stage of a view computes (CLIENT-55). A title needs only the kernel, and so does
an outside link: its labels say whether a person entered the address
(CLIENT-110). For an inside link one answer is missing in the
browser, the address of the row or instance (`LinkResolver::inside`). The server
sends these addresses beside the rows of the views that the browser computes. A
link to a row that the page just added opens after the answer. Until then the page
shows the text of the link. An address that a person just entered also becomes a
link with the answer, because only the server has the evidence that they entered
it.

A view with a text control or a guest frame can also go as rows. The core leaves
a text control blank if the component may not have the text (CLIENT-62). The
server has the same rule for finished views.

**R2.3.** A view can read a wish, or a field of an instance that one of its rows
refers to. The server has looked up these values for the person to draw the
finished view. It sends them with the rows of the view, each with the labels that
ruling 4 names, if the person and the display may read them, and again when they
change (REPLICA-60). A view goes as rows only if the page gets every value that
the view reads.

The browser uses a value unless a waiting press could change it. If a lookup
depends on the instance of the page, every view that looks up a value comes
finished. A press waits if it puts an instance into a row whose fields the page
lacks. So a page that shows the names of the members from Home adds a member's
message at once. The items of a looked-up list count toward the 50 rows that a page
can get.

A search, a list from another space, and a value that only the server computes
still keep their view finished.

A view that came finished can now go back to the page during the subscription, for
example when its list is short again.

**R2.12.** A view can show another pattern and give it values of its own, as in
`<Avatar name={p.name} />`. The browser computes the view and evaluates the pattern
from the result (`exec/src/render/composition.rs`), each value with its label. The
server draws the patterns of a page only if one of them needs it (`draws_parts` in
`bindings.rs`). It does, for example, if it writes to a list that the page gives
it, or reads a field of another instance. The views that show them then come
finished.

When the server saves a row that the browser made, the row gets another
identifier. The pattern in the row keeps its elements and its values of the tab
(`rekey` in `composition.rs`). A handler of the pattern itself names the row, so a
press that runs it waits until the row is saved (CLIENT-141). A press that calls a
verb of the page does not wait.

**R2.13.** A list with the scope `PerUser` has rows of every person in one table.
The page gets the rows of its person with the same limits as those of a list of the
space. The rows of others must not decide how the page is sent, so the server never
counts over the table. A page that the engine evaluates takes the rows from its
evaluation, which has selected them by their owner (`Worlds::collection`). A page
that the directory evaluates can read a list later, and then the store finds the
rows by their owner (`owned` in `holds.rs`). A field that each person has, and whose
declaration limits its readers, still keeps its views finished, because only the
server checks the default that it starts with.

**R2.4.** `Holds::deliver` numbers the rows of a list from zero, so removing the
first row changes every other one, and each is sent again. With 1,000 rows that is
too much. So first a message says for a new or moved row which row comes before
it, as the messages for finished views do (`Edit::Place`).

Today a page gets at most 50 rows and 512 KiB. The time in the core
grows with the rows: a press takes 0.35 ms with 50 and between 3.59 and 5.44 ms
with 1,000. That is below the 16 ms of one frame of the screen.

**R2.5.** The shell ends the subscriptions of a page when the person leaves it.
After the change it hides the page's elements, keeps up to five pages and ten
minutes, and keeps their subscriptions open. The elements stay in the document,
because an iframe loses its state when it is taken out. The server must not count
such a page as present. The message for this is the flag `held` of REPLICA-24. That
rule sets the flag only when a subscription starts, and only for one that the
client draws nothing for. This change lets a subscription get and lose the flag
later, and lets the client keep the drawing. The server stops sending presence,
streams and provisional output to it. A session can have 256 subscriptions. When a
new page needs more, or the server is short of memory, the subscriptions of hidden
pages end first, and such a page then opens as today.

**R2.6.** An instance can get its inputs from the pattern that makes it, as in
`Counter({ value: 2 })`. The store has such a value with its label. The server
fills it into the row of the instance, checks the row for the person and the
display as it checks every other, and sends it. The row stays on the server if an
input in it is a link to another instance or a reference, because the server
checks those again at each read. This is decided for each row, so a link in the
row that a space shares does not keep the person's own row on the server.

**R2.7.** A handler can read a stored value that no view reads, or that only a view
reads which comes finished. The server sends these inputs of the handlers on the
page with the same checks as the rows of a view (CLIENT-49). It also tells the
page which views the page computes. The page keeps sending the choices of the tab
that these views read, so the server can draw such a view from the present choices
if the person may no longer read its rows. A view that reads only values of the
tab is computed by the page too.

The browser says with `computed-views` that it can do this. The memory router does
not pass on what its client understands ([module
17](../specs/compiled-row-runtime/17-connection-and-compatibility.md)). So a page
behind it keeps finished views until the router does.

**R2.8.** `DeliveryKind::select` in `server/src/exec_core/window.rs` chooses who
evaluates a page: the engine of the space, or the directory if the page mounts or
reads other instances or shows the responses of rules. More than half of the presses
of the paired run are on pages of the directory. Both decide with `Holds` which
views the page computes, with the same conditions and the same limits for the
number and size of rows. The directory has read the rows for the finished views
already. It hands a list on only if it read the whole list, from this instance
only, and under the labels of this plan. The rows of an edit in progress
(`installed.branch`) stay with the server.

**R2.9.** The browser checks who may read a value with the same kernel as the
server. So it can predict a write to a field whose policy names only readers. If
the label of the value does not fit, the page shows nothing and the event goes to
the server, which decides (CLIENT-48). A policy that asks who wrote or approved a
value needs evidence that only the server has, and such a write waits. In the
paired run this shows 15 more presses at once. 72 other presses no longer wait for
the work of the server but for a row that refers to another row or to an instance,
which R2.3 and R3.2 change.

**R2.11.** The browser runs a handler that reads a wish or a field of another
instance if the page has all the values that this run reads, and the whole of
each list in which it finds rows by their fields. Otherwise the press waits. Each
view that the press changes follows the rule of R2.1: the page shows its new
content only if it computes this view from all rows that it reads. A handler that
searches in text stays with the server. The server also sends what it found for a
wish that only the handlers of the page read. It does not send a field of an
instance for a handler alone: the page has such a field if one of its views shows
it.

**R2.10.** The page asks for the bytes of a file by the place where it shows the
file (EFFECT-59). The server cannot find this place in a view that the page
computed. So the page also names the file, and the server looks for it in the
rows, the looked-up values and the finished views that it sent to this page.
When it reads the bytes it also checks that the page would still get the file
now, as it does for a place. A name alone gives no access: the server refuses a
file that it did not send to the page. A press that moves or copies a picture
shows it at once. An event that brings a file from the device still waits for
the server, which checks that the file was uploaded. A guest still asks for a
file by its place, and the server finishes the view of such a guest. Most lists
with pictures also read names from Home. This change comes after R2.3 for that
reason: alone it completes 10 of the 849 controls.

### R3. One store in memory

| Change | Content | Where | Done when |
| --- | --- | --- | --- |
| R3.1 | The store crate builds for the browser | `store/`, `wasm/`, `wasm-size-ceiling.txt` | A test in the module creates the tables of each pattern in `patterns/`, and the size and speed limits below hold |
| R3.2 | Send a row once for a session | `abi/src/browser/`, `server/src/exec_core/`, `server/src/directory/routing.rs` | A page with 20 cards that read one list gets the list once |
| R3.3 | Fill the store from the server's messages | `exec/src/client/store.rs` (new), `client/mod.rs`, `client/image.rs` | In every test the store and the present maps have equal rows after each message |
| R3.4 | Read from the store | `exec/src/eval/indexed.rs`, `client/{mod,image,views,projected,prediction}.rs`, and the parts of `server/src/exec_core/{world,projection}.rs` that load rows for the evaluator | `Snapshot.confirmed`, `decoded`, `support` and `held_lists` are gone |
| R3.5 | Waiting presses in a savepoint | `client/prediction.rs`, `client/matching.rs`, `client/session.rs` | The overlay code for waiting presses is gone. The paired run has no new difference |

**R3.1.** `store/src/binding` has about 17,000 lines, and all of it is built only
for the server. The browser needs the part that reads and writes rows: `rows.rs`,
`aggregate.rs`, `groups.rs`, and the creation of tables from `schema/plan.rs`,
which `mod.rs` calls. This part moves to `store/src/tables/`, takes a connection,
and has no file, log, lease or thread. The server's `Snapshot` and the browser's
store both use it. The feature `client` turns it on for WebAssembly.

`eval/indexed/{first,groups}.rs`, `Source::Sqlite`, `Mount` and `InstanceIndex`
lose their exclusion from WebAssembly.

Limits, measured in the real module in Chrome, Safari and Firefox:

| What | Limit |
| --- | --- |
| Size with gzip | Below 1,048,576 bytes. If it does not fit, the limit rises to what was measured, and the pull request says so |
| First screen of an empty browser | At most 30 ms later than before |
| Press with 50 rows | At most 0.6 ms (0.35 ms today) |
| Press with 1,000 rows | At most 5.5 ms (3.59 to 5.44 ms today) |
| `deliver` and `tick` with 50, 200 and 1,000 rows | At most 1.5, 3 and 10 ms (1.21, 2.70 and 9.54 ms today) |

If a press with 50 rows is slower than the limit, R3.4 keeps the decoded rows of
all short lists in memory and uses SQLite only for long lists and for saving. The
rest of the plan does not depend on which of the two it is.

**R3.2.** Two subscriptions can bring the same row in different forms today, because
`Holds::deliver` numbers the rows of a list and `prediction_rows` keeps the stored
values. So this change comes before the store. A message gets a section for ranges
beside the ones for subscriptions. A range names its list, its ends and its
changes, in the one form that [Tables](#tables) describes. A subscription names the
ranges that it reads. The session needs the new feature `ranges` (CONN-7). To a
session without it the server sends what it sends today, until no older build is
in use.

With ranges the server also sends the rows of views that no press changes, if they
are smaller than the finished view. That is what makes a filter of the tab, a
second page over the same list and a page without a connection work.

**R3.3 and R3.4** land one after the other, so that the comparison of both runs in
CI for some days. The seeks of the evaluator select rows from a `World` that the
host fills. The code that fills it from tables is in the server today and moves to
the shared part.

**Presses that wait for an earlier answer.** A press can wait in the browser until
an earlier press has its answer (CLIENT-141). It does so because the browser does
not know everything that the earlier press did to the values of the tab. R3.5 and
R5.3 each remove a part of that reason: a later press then runs on the rows that
the earlier one left, and the browser runs the verbs that a press calls in other
instances itself. Each of the two changes also deletes the waits of CLIENT-141
that it makes unnecessary, with their code. What is left afterwards is a press
after one that the browser cannot run, for example because it reads the clock.

### R4. The same store on disk

| Change | Content | Where | Done when |
| --- | --- | --- | --- |
| R4.1 | The worker with the file | `client/src/worker/store-worker.ts` (new), `wasm/`, `exec/src/client/store.rs` | T-REPLICA-2 and the fault tests pass in Chrome, Safari and Firefox |
| R4.2 | When saved rows go | the same, `shell/src/row/sign-in.ts` | T-REPLICA-10 passes |
| R4.3 | Open a page from the saved rows | `client/src/boot/`, `client/src/host/row-client-host.ts`, `exec/src/client/` | A saved page is drawn before the socket opens, and its elements stay when the server's rows arrive |
| R4.4 | Send only the changes since then | `server/src/exec_core/projection.rs` (`resume`), `store/src/binding/` | Opening a saved page whose lists are all ranges, without changes, sends no row and reads none on the server |
| R4.5 | Several tabs | `store-worker.ts` | T-REPLICA-14 passes |
| R4.6 | Events in the same file, sent and shown again after a reload | `client/src/host/{pending-events,records}.ts`, `shell/src/row/entry.ts`, `exec/src/client/` | A press without an answer is on the page after a reload |
| R4.7 | The budget | `store-worker.ts` | T-REPLICA-11 passes |

**R4.1.** The file layer is the one that keeps its file handles open
(`opfs-sahpool`). It needs no isolation of the page, which the shell could not
have, and it exists in the browsers released since March 2023. The file is named
by the reader and what the delegation permits (REPLICA-1). A renewed delegation
that permits the same opens the same file. It allows one
connection, which is why one worker has the file. Where the browser has no such
storage, as in some private windows, the store stays in memory and the app works
as after R3. A file that cannot be opened is thrown away after its events were
read (REPLICA-45).

This change and R4.2 land together. No build may write rows that it cannot remove.

**R4.2.** Saved rows go in these cases. The list is that of REPLICA-40.

| Cause | What goes |
| --- | --- |
| The server removes a row, because it was deleted or the person may not read it any more | The row |
| The label of a row expires | The row, before anything reads it |
| The server refuses a view because the person may not read it or it does not exist (`policy`, `not-found`) | The ranges that only this view uses, and their rows |
| The server ends the session because its authority ended, or the delegation of the device expires | All rows of that person. Events that were not sent stay |
| The person signs out, or another key is linked to the device | The file |
| The space was restored from a backup (its generation changed) | The rows of the space |

Any other reason, such as a limit, a fault, a busy space or a server that is away,
removes nothing.

The browser compares the end of the delegation with its own clock. It does not
defend against a wrong clock (ruling 1). The shell has no control for signing out
yet, so R4.2 adds one beside the name of the person. It says how many actions were
not sent and go with it.

**R4.3.** The order at the start: read who the person is, open the file, load the
plan and the ranges of the page into memory, draw, connect. The server's first
message says for each range whether it has the whole range or only the changes
since the position that the browser named (R4.4). A whole range replaces the saved
rows of that range. Changes are applied to them, and a row that the message does
not name stays. The core compares the new page with the drawn one and changes only
the differences. A trusted surface is not drawn from saved rows, and a view without
any saved rows shows that it is loading (REPLICA-14). A press before the connection is a press without a
connection (R9), so it works.

**R4.4.** Today the server continues a page from a position only if the page is
simple. `resume` sends everything again if the page has input holds, looked-up
values, members, embedded parts, values of the tab, checks of a role, or text that
several people edit. The reason is that the server cannot tell what changed in the
output of such a page. For a range of rows it can. After the change a subscription
states the position of each range. The server finds the changes since then in the
change index (REPLICA-11), which has an entry for the owner of each written row. It
checks each row against what the person may read, names a removed row only if the
person could read it (REPLICA-52), and sends the smaller of the changes and the
whole range (REPLICA-17). It sends the whole range if the person's access to the
space changed (REPLICA-21). Finished views and looked-up values are sent again, as
today.

**R4.6.** The shell uses `PendingEvents` in memory, so a press without an answer is
lost with the page. The demo page has the queue on disk already
(`PendingEventsStore`, in IndexedDB) and knows how to ask for the outcome of an
event that may have run. The shell takes over that logic with the file as its
storage. After a start the core runs each saved event on the saved rows, so that
the page shows its result before there is a connection. When the first message of
the server has arrived, the core runs the events that still wait again, on the new
rows, and only then sends them (REPLICA-35). A result that no longer follows from
the rows goes away at that moment, as after every message of the server
(CLIENT-45).

### R5. Other instances

These need 12.5, after which every embedded instance has a subscription of its
own, and 9.2, after which a call that writes in another instance commits in one
event.

| Change | Content | Done when |
| --- | --- | --- |
| R5.1 | Lists that show the instances that they refer to are sent as rows, each instance with its own subscription (`demand.rs`, `holds.rs`) | A list of cards, each an instance, shows a removed card at once |
| R5.2 | A view that reads an export of another instance is computed from that instance's rows, if the store has its plan and its ranges. Otherwise the export is a looked-up value (R2.3) | A press in a card changes the count on the board at once |
| R5.3 | A press that calls a verb of another instance is predicted in both, if the store has what both handlers read | "Done" in a card closes the topic on the board at once |

A prediction in another instance has the same limits as on the server: the called
handler runs with the plan, the rows and the labels of its own instance. If the
store lacks an input of the called handler, the whole press waits. A press never
shows one half of its result.

Where: `exec/src/client/{member,prediction}.rs`, `server/src/exec_core/{holds,demand}.rs`.

### R6. Long lists

Topics shows 50 rows of a list with thousands. A range covers the window and some
rows after it.

| Change | Content | Done when |
| --- | --- | --- |
| R6.0 | The specs pull request for a row that waits | The specification says what a waiting row in a list may reveal |
| R6.1 | The server sends a range of an index with its ends | The window of Topics comes as rows, and its first message is not larger than today |
| R6.2 | The browser inserts, moves and removes a row inside a range | A tick, an edit, a new row and a removed row show at once in the window |
| R6.3 | Counts and exact sums over a list that the browser does not have whole | "120 open" becomes "119 open" at once |
| R6.4 | Rows before and after the window (REPLICA-23) | Scrolling by one page sends no request that the person waits for |

**R6.0.** The server sends a row of a range only if the person and the display may
read all of its fields. A row with a field that they may not read comes finished,
and its controls wait. The owner accepted on December 25, 2026 that a person can
learn from this that the row contains something hidden. CFC does not state it.

**R6.1.** A range is one part of one index: equal values for the first fields and
an interval for the next. The server has these seeks for the lists that
[Look up the rows of a filtered list](lookups-in-views.md) covers. Steps 1, 6 and
7 of that plan decide which pages get ranges. The position of a row in a list
without a sort order can reveal how many rows of other people lie between
(LABEL-81). So the places are relative to rows that were sent, as in every range
(R3.2).

**R6.2.** The browser knows the sort key of the edited row and both ends of the
range. If the new key is inside, the row moves there. If it is outside, the row
leaves the window, and the next row of the range takes its place. If the range has
no more rows, the list is shorter until the answer.

**R6.3.** The server sends the count as a finished value. For a waiting press the
browser knows the old and the new version of each changed row, so it can add the
difference (CLIENT-49). This works for a count and for a sum of bounded integers
or decimals. A sum of `number` values depends on the order of the additions, so it
has no incremental form (VIEW-25) and waits. For a smallest or largest value the
difference works unless the changed row had that value. Then the value waits too.

### R7. Values of one tab are rows

A field or list with the scope `PerSession` belongs to one tab. Today it has its
own storage, messages, limits and recovery. After this step it is a row with the
tab as its partition, in the same tables, with the same windows, seeks and
indexes.

| Change | Content | Where | Done when |
| --- | --- | --- | --- |
| R7.1 | Tab rows in the browser's store | `exec/src/client/{session,tab_lists,mod}.rs` | `SessionOverlay` and `tab_lists.rs` are gone |
| R7.2 | A copy on the server, in memory | `server/src/resolve/session.rs`, `store/src/tables/`, `exec/src/eval/indexed.rs` (`Mount::supports`) | A view on the server filters by a field of the tab through an index |
| R7.3 | An event returns its changes to tab rows as rows | `server/src/exec_core/{dispatch,columns,answers}.rs`, `server/src/directory/application/`, `abi/src/browser/` | The tests of 5.4b and of labs#11260 pass on the new path |
| R7.4 | Remove the old path | the files above, CLIENT-7, 53, 54, 142, 143, 144 | No message has a type of its own for tab values |
| R7.5 | Save the rows of a tab | `store-worker.ts` | A draft is there after a reload |

**Who has which copy.** The browser has the main copy. A change that only the tab
needs stays there, and nothing is sent. The server gets the rows of a tab only if
a handler that it runs or a view that it computes reads them. The plan says which
these are.

**On the server** the rows are in an SQLite database in memory, one for each tab.
They are never in the file of a space, its log or its backups (DATA-24). The
evaluator reads a view from one snapshot today (`Mount::target`). It gets a second
one, so that it reads a session relation from the tab's database and every other
one from the space. This gives
`PerSession` the indexes that
[labs#11722](https://github.com/commonfabric/labs/pull/11722) gives to `PerUser`.

**Messages.** The browser sends changes of tab rows as row changes with a running
number. An event states the number that it was made at. Messages of a session
arrive in order, so the server has the rows when it runs the event. If the server
has dropped the copy, it asks, and the browser sends all rows that the plan names.
The browser sends the labels of the rows as claims, as it does for the values of
an event (CLIENT-140). The server joins the label that the field declares. A list
that not everybody may read can then be sent too, which CLIENT-53 forbids now
because the message has no labels.

**An event with both.** A handler that writes stored rows and tab rows is one
event. Its changes to the tab come back in the frame of the commit, as changes of
rows. A refused event changes nothing. After a lost connection the browser asks
for the outcome and gets the same changes. The server keeps them until the browser
has confirmed them (CLIENT-144), also if it drops its copy of the tab. Otherwise
the older rows of the browser would replace them.

**Limits.** 1 MiB for a tab and 256 MiB for a server process. At the limit the
server drops the copy that was used last the longest time ago and asks for it
when it is needed again. A single tab with more than 1 MiB of rows that the server
needs gets the present refusal `budget`.

**The open pull requests.**
[labs#11765](https://github.com/commonfabric/labs/pull/11765) (5.4b),
[labs#11260](https://github.com/commonfabric/labs/pull/11260) and
[labs#11320](https://github.com/commonfabric/labs/pull/11320) repair behavior that
people meet now. They can land before this step. Their tests then say what R7.3
has to do. No further message type for tab values is added after them.

What stays as it is: a rule cannot read tab rows (CLIENT-56), and a stored row
cannot refer to one.

### R8. New instances

A handler that creates an instance is not predicted today. The browser cannot
make the identifier, and it does not have the plan of the new instance.

| Change | Content | Done when |
| --- | --- | --- |
| R8.1 | Send the plans that a control of the page can create an instance of, after the first message (they are kept, REPLICA-59) | The plan is there before the press |
| R8.2 | Predict the creation. The new row and the new instance get provisional identifiers (CLIENT-46). The browser runs the initial values of the new instance | "New card" adds the card at once |
| R8.3 | Show the new instance from the store. It has no subscription until the server names the instance. Then the subscription opens and the elements stay | The new card shows its content at once |
| R8.4 | A press in the new instance before the answer names it by the event and the place that created it, as CLIENT-46 does for rows | A person can type a title in a new card at once |
| R8.5 | The shell opens a new instance as a page before it has an address, and sets the address when it arrives | "New chat" opens the chat at once |

The identifiers of rows of a tab and of initial rows are made from the identifier
of the instance. So when the server names the instance, the browser renames all of
it in one step: the rows and their owner, the drafts, the subscription and the
presses that wait.

If the server refuses the creation, the card goes away, and every press that was
made in it is refused with it. The page says why, and a typed text goes into the
list of refused actions (REPLICA-37). An instance in a new space needs the server
first and waits.

Where: `exec/src/client/{prediction,matching,member}.rs`, `server/src/exec_core/`,
`compiler/src/needs.rs`, `client/src/host/row-client-host.ts`,
`shell/src/row/navigation.ts`.

### R9. Without a connection

| Change | Content | Where | Done when |
| --- | --- | --- | --- |
| R9.1 | The app starts without a connection. A service worker keeps the files of the build by their digest and answers a page request with the saved shell | `shell/src/service-worker.ts` (new), `server/src/{http,page_policy}.rs`, `client/src/boot/{assets,reload}.ts` | With the server stopped, a new browser window draws a saved page |
| R9.2 | The server description is saved for the time it states | `client/src/host/transport.ts` | The same |
| R9.3 | The queue: limits, the two kinds of REPLICA-32, the list of refused actions | `pending-events.ts`, `shell/src/row/waiting.ts` | T-REPLICA-8 passes |
| R9.4 | Hold pages that the person has not opened yet | `shell/src/row/`, `server/src/directory/routing.rs` (REPLICA-24, 28, 29) | The pages that the Home list shows open without a connection |

**R9.1.** The service worker serves files and nothing else. It never sees a row or
a key. When the server announces another build, the app loads that build as today.
The update of the service worker and `reload.ts` have to agree on one build, so
this change starts with a test of an update while two tabs are open.

**R9.4.** The first version holds the pages that Home and the open page link to,
within the budget, when the app has been idle for ten seconds. Such a hold does
not keep a space awake (REPLICA-28).

#### What works for an instance that is held whole

| Action without a connection | From |
| --- | --- |
| Open it and look at it, also after a restart | R4, and R9.1 after the browser was closed |
| Edit fields, tick, add, remove and sort rows | R4 |
| Filters, choices and drafts of the tab | R4, and all lists after R7 |
| Search in a list with an ordinary filter | R6 |
| A press that changes another instance that is also held | R5 |
| Create an instance of a pattern whose plan is held, and work in it | R8 |
| Edit a text that several people edit | Edits are queued. Text of other people is merged when the server answers |
| Search by meaning or in the text index, ask a model, read a page of the web | Never. The page shows the last result |
| Reviewed controls | Never. They need a fresh proof (REPLICA-31) |
| Pictures and files that were not opened before | Not in this plan |

### R10. Remove what is no longer needed

- `data-pending-*` previews, in 29 files under `patterns/` and in
  `client/src/render/pending.ts`. They show what an author expects and not what
  the handler does. No new ones are added from now on, except where the server has
  to answer, such as a reviewed control. The count shows which controls still need
  one.
- `prediction_rows` and support rows as mechanisms of their own, after R6.
- `client/src/boot/retention.ts`, which only its test uses, after R4.
- `show-changes-at-once.md` moves to the history after R6.

## Order

```text
R1.4 ─ R2.1 ─ R2.6 ─ R2.7 ─ R2.8 ─ R2.9 ─ R2.2 ─ R2.3 ─ R2.12 ─ R2.13 ─ R2.10 ─ R2.11 ─ R2.4
R1.3 ─ R3.1
R2.4, R3.1 ─ R3.2 ─ R3.3 ─ R3.4 ─ R3.5
R1.1, R1.2, R3.5 ─ R4 ─ R9
R3.5 ─ R6 (after R6.0)
R3.5 ─ R7
R3.5, 12.5, 9.2 ─ R5 ─ R8
R2.5 ─ at any time
```

R1 to R4 come first and in this order. R2 and R3.1 can run at the same time. R3.2
uses the relative places of R2.4. R4 needs R1.2 and follows directly after R3. R5,
R6 and R7 touch different files for the most part and can run at the same time
after R3. R8 needs R5. R9.1 needs R4.3.

The changes that give the most for their size are R2.2 and R2.3. They do not wait
for SQLite.

| Depends on | Why |
| --- | --- |
| [labs#11755](https://github.com/commonfabric/labs/pull/11755) (12.5) | R5 assumes that an embedded instance has its own subscription |
| [labs#11759](https://github.com/commonfabric/labs/pull/11759) (9.2) | R5.3 predicts what one commit does |
| [labs#11765](https://github.com/commonfabric/labs/pull/11765) (5.4b) | R7.3 takes over its tests |
| [labs#11459](https://github.com/commonfabric/labs/pull/11459) | What a creating handler reads, for R8 |
| Steps 1, 6 and 7 of [lookups in views](lookups-in-views.md) | Which lists have a range, for R6 |
| [specs#143](https://github.com/commonfabric/specs/pull/143) | Rulings 1 to 4. Code may land before it, with the marker |

## Risks

| Risk | What we do |
| --- | --- |
| SQLite and decoding are slower than the maps for a short list | The limits of R3.1 decide before anything depends on it |
| The browser shows something that the server then changes | The paired run. A difference is a defect of the prediction, and not a reason for another refusal |
| A second implementation of the server's rules grows in the browser | Both sides use one crate for tables, evaluator and kernel. A rule for the browser alone needs a reason in its pull request |
| A saved row outlives the person's access | It goes with the next connection, with its expiry or with the delegation. The owner accepted the time in between |
| Two tabs with different builds use one file | The file states its format. A build that does not know it uses memory only, and leaves the file alone until the older tab is closed |
| The first page gets slower because more is sent | The server compares sizes (R2.4 and R3.2) and sends plans for later presses after the first message |
| The server holds more for tabs and pages in the background | Limits in R2.5 and R7.2, and these go first when memory is short |

## What this adds

Every wait, limit, refusal, label and state that the plan adds. A change that
needs another one names it in its pull request.

| Kind | What | Change |
| --- | --- | --- |
| Wait | A part that a press opens stays closed until the answer if it has a value that only the server can compute, in a view that the server finishes | R1.4 |
| Wait | A link to a row that the press adds, or to an address that was just typed, shows as its text until the answer. Before, its whole view waited | R2.2 |
| Wait | An event is sent after it is saved on disk (REPLICA-33). The result is on the page before that | R4.6 |
| Wait | A press waits if it puts an instance into a row and the page lacks a field of it that a view reads. Before, such a view waited at every press | R2.3 |
| Wait | A press or typed text that a pattern inside a view handles itself waits for the answer that saves the row which it names or is in. Before, the whole view waited | R2.12 |
| Wait | An event waits for one round trip if the server dropped its copy of the tab's rows | R7.2 |
| Limit | 1,000 rows and 512 KiB of rows for a page beside its windows. Above it, views come finished | R2.4 |
| Limit | Five pages and ten minutes in the background | R2.5 |
| Limit | 200 MB on disk for a person and a deployment. Above it, the pages that were used last the longest time ago go | R4.7 |
| Limit | 1 MiB of rows of a tab on the server, 256 MiB in all | R7.2 |
| Limit | 1,000 queued events, 10 MB and 30 days. At the limit a press that would send an event is refused with the reason. A change of the tab alone still works | R9.3 |
| Refusal | None beside the last line. A file that cannot be used turns saving off and refuses nothing | R4, R9 |
| Label | None. `Expires` is set where an author wrote a lifetime | R1.2 |
| State | A page learns which views it computes (`computed-views`), the addresses of the links in them (`computed-links`), and the values that the server looked up for them (`looked-up-values`) | R2.7, R2.2, R2.3 |
| State | A page also gets the values that the server found for the wishes of its handlers. When one changes, the server sends it | R2.11 |
| State | A page names the file that it asks for, if the server offers that (`computed-files`) | R2.10 |
| State | The browser keeps for each row that it made the identifier under which it first showed the row | R2.12 |
| State | A view is `stored` or `current` (REPLICA-14). The shell reads it, a pattern cannot | R4.3 |
| State | A subscription is `held` (REPLICA-24) | R2.5 |

## Open decisions

1. **What a page from saved rows says.** Proposed: nothing while the browser is
   connecting. After two seconds without a connection the shell shows one line,
   "Not connected. This page is from 10:42." The page works as usual.
2. **How much to hold ahead (R9.4).** Proposed: what Home and the open page link
   to. The alternative is a switch "Keep available offline" on a space, which holds
   all of it.
3. **The numbers** under [What this adds](#what-this-adds). They are starting
   values that the measurements of each change confirm or replace.

None of them holds up R1 to R3.
