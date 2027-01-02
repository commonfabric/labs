# Show a change before the server answers

On most pages a tick, a new row, a removed row or a renamed row shows only when
the server has answered. Each change waits for one round trip, on a slow
connection visibly so. This plan shows the change at once. The counts come from
the compiled plans of all 186 entries in `patterns/`, and the last section says
how they were made.

- [x] Step 0: a sign on a control that waits
      ([#11262](https://github.com/commonfabric/labs/pull/11262))
- [x] Exact count from the compiled plans
- [x] Step 1: send the rows of a short list for eligible views of shared data
- [x] Step 2: draw choices, ticks, new rows and removed rows at once
- [x] Step 3: time in a new row
- [x] Step 4: handlers that read a whole list
- [ ] Step 5: long lists, in [Keep the rows in the browser](client-row-store.md)

## What a person sees

| Step | Today | After the step |
| --- | --- | --- |
| 0. A sign | A press on most controls changes nothing until the answer | After 150 ms the pressed control pulses until the answer, in every pattern |
| 1. Rows of a short list | A finished view waits for the server even for a choice of this tab | A choice can show at once outside the rows of a list when the page holds the inputs |
| 2. Choices, ticks, new and removed rows | A tick changes the box, and the page still says "1 left, 0 done". "Edit" on a row waits | The row, the count, the list and the editor change at once |
| 3. New rows with a time | The row appears with the answer | The row appears at once. Its time can change by some seconds with the answer |
| 4. Handlers that read a whole list | "Clear completed" waits | It shows at once if the page holds the whole list |
| 5. Long lists: Topics, chats | Almost everything waits | Steps 2 and 3 work for the rows that are shown |

A change of stored rows, such as a tick, shows at once only with steps 1 and 2
together. A choice of this tab needs only step 1, because the browser runs its
handler already. A slow connection makes every step more visible. With the
server nearby, they save one round trip and the server's own time.

Fourteen example pages with real data have 44 presses. On 31 of them the
handler changes only this tab or this person's session, and the page waits
because it holds finished views. On 13 of these 31 the press also changes a part
of the page that reads no list.

A trial with small patterns on a root page shows what step 1 can give. There the
browser holds the rows:

| What depends on the choice | Before the answer |
| --- | --- |
| A text beside the buttons | Complete |
| The same, on a page with a title | Nothing. The title makes the page a finished view |
| A text beside the buttons, and a mark in each row of a list | The text. The marks come with the answer |
| A mark in each row, where each row is an embedded pattern that gets plain values | Complete |
| The same, beside an embedded pattern that gets the whole list | Nothing |
| A text, where the buttons are in an embedded pattern | Nothing |

So marks inside the rows of a list need step 2 as well, and the last two cases
need the embedded patterns to be decided one by one.

## Why the page waits

A press waits if its handler needs information the page lacks, such as
the result of a search or rows outside a window.
The compiler checks what a handler reads and calls. The browser can run
eligible handlers only where it has the rows that the handler needs.
For example, a finished view can show two titles without supplying either
stored row. An input hold gives the page the complete inputs of that view.

The server first decides which views it must compute (`Demand::new` in
`runtime/core/server/src/exec_core/demand.rs`). The count below measures that
decision before choosing input holds, for a page of a version that computes no
views. An instance added to a space begins with finished views for the whole
page. So does a root with a field private to one person, a computed link, title
or image, a reviewed control, or a value of another instance.
`exec_core/holds.rs` then tests which individual views can use rows. A view with
such a control stays finished, and the other views of its page can use rows. A
view with such a link, title or image, or with a value of another instance,
stays finished too if the page is of a version that cannot compute it.

143 of the 186 entries have a page. The table counts the reasons for finished
views on a page that is the root of its space:

| Reason | Pages | Pages with only this reason |
| --- | ---: | ---: |
| None | 78 | |
| A link, title or image address that the server checks | 49 | 22 |
| A value of another instance, which the server reads | 27 | 2 |
| A field with fewer readers than the space | 7 | 5 |
| A form that names its reviewed writers | 7 | 3 |
| Embedded patterns that the server puts together | 10 | 1 |
| Text that several people edit, or an answer from another service | 4 | 4 |

Everywhere else "not the root of its space" is one more reason, for all 143
pages. So step 1 narrows that reason first, together with the rule for text
fields, which concerns 52 of the 378 views. Then come the addresses.

There is a separate rule for a root page (`!directory` in
`demand.rs`): `prediction_rows` sends a stored row of a list that has an index
and a fixed length, if every field of the row is already on the page.

## How many controls each step covers

550 of 1,032 controls have a handler that the compiler does not predict.

| What the handler needs | Controls | Shown at once after |
| --- | ---: | --- |
| Only fields of the page | 25 | Step 2, if their part of the page is not a long list |
| The row of the click, a new row, a removed row | 110 | Step 2 for a short list, step 5 for a long one |
| One of these two, and the time | 22 | Step 3 |
| A row that is found by the value of a field | 110 | Step 4 for a short list, otherwise the answer |
| A whole list in another way, such as `length` or `for` | 166 | Step 4 for a short list, otherwise the answer |
| Another instance, a trusted control, the owner, a file or a random number | 117 | Never, except that a press shows at once if it only reads a wish or a field of another instance that the page has. The others keep the sign of step 0 |

The other 482 controls have a predicted handler, for example for typed text.

Of all 1,032 controls, 188 change only views that the browser can compute once it
has the rows. For 799, at least one of the changed views needs the server,
mostly for an address, for a private field, or because it shows a value of
another space. The other 45 change nothing that a view of their page reads.

The plans have 235 lists. 167 of them need nothing but rows. The source gives a
bound for only 15, and it is 200 or less for 13 of these. So whether a list is
short depends almost always on its rows, and the server has to count them.

## The steps

### 0. A sign without work by the author

If a press has no answer after 150 ms and the page shows no result, the pressed
control pulses and gets `aria-busy`. The sign ends when the page changes for the
press, or with the answer, a refusal or the end of the view. While the server is
busy or the connection is lost, an open press keeps it. A control that asks for
a separate confirmation gets the sign only after that. The [client
specification](../specs/compiled-row-runtime/09-client-and-rendering.md) has the
full rules under "The sign on a pressed control".

### 1. Send the rows of a short list

Module 30 specifies an _input hold_ ([REPLICA-8 to
REPLICA-10](../specs/compiled-row-runtime/30-client-replica.md#holds)). The
server sends the rows that a view reads, and the browser computes the view. This
step takes that part of module 30, without the copy on the device.

The browser already computes each view for which the server sends no result, and
a page can already mix both kinds. Later changes of rows that a page holds
already arrive as changes of single rows. So the message format stays. The
server has to do these things:

- **Decide for each view.** A shared list can be independent of the page's
  private fields. A checked link can depend on a field of the same list.
  If the page is of a version that cannot compute links, the view with the link
  stays finished, and another view of the list can use its rows.
  "Not the root of its space" protects values that are not in the instance's own
  rows. The pattern that creates an instance passes inputs to it, and a field
  can be linked to a value of another instance. The server adds an input where
  the stored row has no value (`DirectoryInputs::bind`), and puts the linked
  value with its label for this reader in the place of the stored one
  (`apply_references`, both in `exec_core/install.rs`). An instance can also
  lend a list. With the stored row of its fields alone, the browser would
  compute from another value or from none. A lent list stays on the server. So
  does the row of the fields if one of its inputs is a link or a reference. If
  all supplied inputs are plain values, the row goes to the browser with these
  values and the plan defaults in it. An input with neither stays absent in the
  row, so the browser finds no value where the server finds none. The server
  checks every field before and after it fills them in.
  If the person loses access to an instance input, the server empties
  the whole page and keeps the subscription (`reader_policy` in
  `exec_core.rs`). It withdraws even the rows of independent lists in the
  same frame as the views.
- **Send the rows of a list** if all of this holds:
  - The person and the display may read every row of the list and all of its
    fields, also a field that a row lacks. `Admission::admits` decides this, as
    it does for the rows of `prediction_rows`. If one row fails, the whole list
    stays a finished view, because a count over the other rows would be wrong.
  - The list is short. The bound follows from the measurement of the drawing,
    and not from the number of bytes alone.
  - The view reads no search and no list of another space. What a wish found
    and the fields of other instances go as looked-up values (REPLICA-60), if the
    page is of a version that can use them. Otherwise the view stays finished. A
    view that reads an ordered index keeps its window even if a later
    installation removes the index.
- **Leave out the finished views** that read only such rows. This includes text
  fields such as `value={item.title}`. If a component may not have the text, the
  page leaves the text control blank, by the same rule as the server.

The server keeps its projection for checking the next change. It considers holds
for views that a predicted handler changes, including counts and lists outside
the control's template. Unrelated lists keep their windows and delta resume. A
view with a reviewed control or an editor of shared text stays with the server
for now, and so does a view with a file for a guest or on a page of a version
that cannot name a file in its request. A view with an embedded pattern stays
there if the server draws the parts of the page or the browser opens each of
them by itself. A tab keeps sending its selections for a collection even when
its complete rows replace a window. Where the browser cannot identify all the
controls needed for a later change of hold, the views that read these controls
keep their finished windows. If no view reads them, every view does.

A reconnect tells the server the position of the page. That position
cannot tell it whether an earlier frame replaced rows with a window.
Where the choice can vary, the server sends a fresh first message.

For an instance added to a directory, the server can reuse the list it
confirmed for that reader when the owner, generation and revision are
unchanged. It checks each row against the current selection, labels and
limits. It reads a singleton before filling defaults so the check covers
the stored absence of a field.

A scan of the in-memory table visits at most 51 slots. If the scan
cannot finish there, an ordinary root keeps its window. For an instance
added to a directory, the server can instead seek that instance's rows
by owner in the store. A configured collection can have several authors
as owners. If the server already has the complete selection for this reader
at the current revision, it reads those rows by identifier and checks them
again. Otherwise a collection with excluded owners keeps its window. The
size of a sibling instance cannot change the choice.

The limit across the page is 50 rows and 512 KiB of decoded field values.
Positions start at zero and have no gaps. A large value or an unreadable
row keeps the entire list on the server. The byte test comes after the
clearance checks.

If a later change breaks one of the conditions, the server sends finished views
until all of them hold again. The owner decided on December 25, 2026 that it may do so without a
further rule. For example, Ada and Ben share a list, and Ben's ticks show at
once. Ada adds an item that Ben may not read. Ben's page does not show it, but
while the item is in the list each tick waits for the server. Ben can conclude that the list
holds something withheld, but not what it is. REPLICA-10 permits this
switch without any further refusal.

[Spec proposal 143](https://github.com/commonfabric/specs/pull/143) records
the decision in §8.17.8. Where the collection declares `skip`, one withheld
row and many cause the same switch. A further hidden arrival causes no
frame by itself. A strict read keeps its ordinary refusal. The check covers
the entire collection before any filter. The code carries
`// SPEC-PENDING https://github.com/commonfabric/specs/pull/143` until the
ruling lands. The durable audit of omitted rows remains an
[open problem](language-and-runtime-features.md).

The trial on December 26, 2026 delivered a first message with the rows
and drew a title for each. The second view added the position of each row
with `indexOf`. Times are medians of 13 runs of `deliver` and `tick` in the
browser's WebAssembly module under V8 after five warmups. They exclude
DOM work. Steps count function evaluation in the corresponding server
projection. The trial raised the row limit to measure the larger lists.

| Rows | Title | Steps | Position and title | Steps |
| ---: | ---: | ---: | ---: | ---: |
| 50 | 1.21 ms | 358 | 0.81 ms | 1,108 |
| 200 | 2.70 ms | 1,408 | 2.64 ms | 4,808 |
| 1,000 | 9.54 ms | 7,008 | 11.62 ms | 26,008 |

The limit of 50 leaves time for DOM updates and slower devices.

### 2. Choices, ticks, new rows and removed rows

**Which handlers.** The compiler lets a handler be predicted if it reads and
writes the row of the click, adds a row, or removes a shown row. "Is this row
still in the list" and "who acts" are allowed, because the page knows both. That
includes `if (s.items.includes(item)) s.selection = item`, which changes only
this tab. The compiler and the verifier also allow a handler that the parent
pattern passes in, if that handler itself is predicted.

**Draw from the visible state.** The browser applies pending edits in order
to a working copy of the rows. It draws the page and its embedded patterns
from that copy. Filters, order, counts and list membership follow from the
ordinary evaluation. Only a page with trusted places needs a second drawing
to restore the confirmed values and the branches and lists that show them.

The December 26, 2026 trial changed one title after checking membership.
The table gives median WebAssembly `submit` times in V8 for 26 presses
after ten warmups. Each press returned the changed text. The times exclude
delivery, the first drawing and DOM work. Only the trial raised the input
limit to 1,000 rows.

| Rows | Title | Position and title |
| ---: | ---: | ---: |
| 50 | 0.35 ms | 0.30 ms |
| 1,000 | 3.59 ms | 5.44 ms |

**Which new row is which.** A predicted row is matched with the server's row by
the statement that created both and by their order there (CLIENT-46). In a loop
this can be the wrong row. For example, a handler copies all open items. The
page knows of B, and the server also has A, so the page would take its B for the
server's A. A press on B before the answer stays pending until the server answers.
It is refused then and reaches no other row. Focus and typed text must stay
with B. The page keeps an element only if the statement created as many rows
on the server as on the page, each confirmed row has the predicted values,
and no two of these rows have the same values. Otherwise the page builds new
elements from the confirmed rows.

**A view that the server evaluates** and that has no incremental form, such as a
search, keeps its confirmed rows until the answer (CLIENT-49).

A smaller step without rows is possible: the browser removes a row from the
finished view, or keeps the ticked box. It is not planned. The box would be
ticked beside "1 left, 0 done", and it needs a second way of drawing that this
step removes again.

### 3. Time in a new row

The page uses the browser clock at the press and keeps that time when it
runs the handler again. The server gives the event its own time (SERVER-16).
A handler reads whole seconds with `ctx.time` or the same time in milliseconds
with `Date.now()`. When the confirmed row replaces the predicted one, its
time can change and a sorted list can put it in another place (CLIENT-50).

If the handler reads the time and then throws, the page sends the event
without showing the failure or any partial edits. The server's clock can
decide otherwise (CLIENT-48). A throw before the read still ends the press
on the page. A random draw waits for the server so it shows only one result.

### 4. Handlers that read a whole list

The page can count a shared list, find a row by a field or clear completed
items when it holds the complete list from step 1. It checks at the scan or
lookup, including on replay. A complete empty list counts as zero. An empty
finished view can hide rows, so the page waits for the server and shows none
of the handler's writes, including those before the read.

A tab has its own lists. When a handler scans one and writes stored rows,
the server checks the rows that the event can state (CLIENT-53). A list that
each person has goes to the page with the rows of this person only, and a
handler can scan them as it scans a shared list. A following press can name a
personal row that the first press created and chose (CLIENT-46).

### 5. Long lists

Topics shows 50 rows of a list that can have thousands. For a shown row the
server adds the fields that the handlers of its controls and the computation of
the row read (support rows, CLIENT-49). The browser computes the row again and
changes the finished view: replaces the row, removes it or adds a new one. Where
the order or the filter needs more, the list waits for the answer.

This is step R6 of [Keep the rows in the browser](client-row-store.md), which has
the design and the measurements. The comments of a topic are not on the page before the
topic is open, so they come with the answer in any case.

## When the server decides otherwise

| Case | What the page does | Exists |
| --- | --- | --- |
| Refused | Takes the change and all changes that build on it back, and shows the reason | Yes (CLIENT-48) |
| Another order | Moves the element. Focus and text stay | Yes (CLIENT-33) |
| A filter hides the row | The prediction uses the same filter. If the server's rows differ, the row goes with the answer | Yes |
| The server created other rows | A predicted row becomes the server's row only if their values agree. Otherwise it is removed, and the server's row is added | Yes |
| Somebody else changed the row | The handler runs again on the new row | Yes (CLIENT-45) |

A trusted place always shows confirmed values. A predicted row is no evidence of
its author: a view that asks for proof (`principalOf`) shows it only after the
answer.

## What may reach the page

Steps 1 and 5 send rows and fields that the page does not show. Each needs the
clearance of the person and of the display, for the row and for all of its
fields, also for a field that the row lacks. The other steps send nothing new.

A control can then show its result at once on one row and wait on another. What
the server withholds may follow only from the plan, which names the fields that
a handler can read, and from the stored labels. It never follows from a value
that the person may not read: not from its kind, a `null`, its length, or the
branch that the handler would take. Then a person learns only that there is
something that they may not read. The owner accepted that on December 25, 2026
([Decisions](#decisions)). The CFC specification does not state it yet, so step
5 needs a specs pull request that does, before its code (R6.0 of
[Keep the rows in the browser](client-row-store.md)).

Steps 1 and 5 each get a test with two states that differ only in the hidden
value. The person's page receives the same bytes in both, and the same controls
wait.

## Bytes

First message of a page, measured with the server of 89ba795313. The bytes are
those of the finished views and the page's own fields.

| Page | Finished views, measured | The same with gzip, measured | Rows instead, calculated without gzip |
| --- | ---: | ---: | ---: |
| Check list, 50 items | 45,555 | 4,363 | About 6,700 |
| Check list, 1,000 items | The page does not open | | About 137,000 |
| Topics, 50 topics | 13,616 | 2,998 | Step 5 |
| Topics, 1,000 topics, 50 shown | 13,736 | 2,997 | Step 5 |

The last column is calculated from the encoding of a row with title, done and
quantity. Compare it with the first figure, 45,555, and not with the one for
gzip. How small the rows get with gzip is not measured yet. The server of
89ba795313 opened that check list with 200 items and not with 300. The one of
d446443222 opens it with 300. More were not tried.

| Step | Browser module, estimated unless measured |
| --- | --- |
| 0 | 0, and about 2,300 bytes of script before compression |
| 1 | Below 1 KB |
| 2 | Measured size of 673,498 bytes with gzip at `ad94a243b7` |
| 3 | Measured growth of 765 bytes with gzip, to 674,263 bytes |
| 4 | Measured growth of 1,647 bytes with gzip, to 675,910 bytes |
| 5 | Unknown |

The builds for steps 2 through 4 share the same base, `0a2c166b97`.
The temporary limit of the module is 1,048,576 compressed bytes
(`runtime/core/wasm-size-ceiling.txt`), giving ample headroom for steps 1, 2
and 4 before a later pass shrinks the module back down. The
page's script may have 750,000 bytes before compression, and has about 740,000.

## Decisions

The owner decided these on December 25, 2026.

1. A new row looks like every other row before it is confirmed. If the server
   refuses it, it goes away and the reason appears. For example, a new item
   "Milk" appears in normal text.
2. The time of a new row may change by some seconds with the answer, and rows
   that are sorted by time can then change places once. Step 3 uses this.
3. The server may change from the rows of a list to finished views without a
   further rule. Step 1 uses this.
4. In a long list, such as a chat or Topics, a press may show at once on some
   rows while others wait for the server. A row that waits can reveal that it
   contains something that the person may not read, but not what. Step 5 uses
   this.

The limit under [What may reach the page](#what-may-reach-the-page) applies to
the fourth: what the server withholds follows from the plan and the stored
labels, and never from the hidden value.

## How the counts were made

`deno task check-row-patterns --out DIR` keeps the compiled plans of all
entries, and the example `count_pages` of the crate `commonfabric-core-server`
reads them. Its first lines have the command. It uses the server's own
`Demand::new` for the reasons. The count treats each entry as a root page and does not
assume the client has negotiated opening embedded instances on its own.
`exec_core/facts.rs` places the views and the controls, and the compiler's
`needs.rs` reads what their functions do.

- The counts say what is possible. Whether a person may read every row of a list
  follows from the labels of the rows and not from the plan.
- An embedded pattern has a plan of its own. Its controls are not counted for
  the page that embeds it.
- A control counts as changing a view if the view reads the list that the
  handler writes, also if the handler writes another field.
- A handler that reads the time and also a list is counted for the list. It
  needs step 3 as well.
