# Show a change before the server answers

On most pages a tick, a new row or a removed row shows only when the server has
answered. This plan shows it at once. The counts come from the sources of all
111 entries in `patterns/`, and the last section says how they were made.

- [ ] Step 0: a sign on a control that waits
      ([#11262](https://github.com/commonfabric/labs/pull/11262))
- [ ] Exact count from the compiled plans, and a trial that measures the drawing
- [ ] Step 1: send the rows of a short list instead of its finished view
- [ ] Step 2: draw choices, ticks, new rows and removed rows at once
- [ ] Step 3: decide for each view, not for the page
- [ ] Step 4: time in a new row
- [ ] Step 5: handlers that read a whole list
- [ ] Step 6: long lists, with a design of its own

## What a person sees

| Step | Today | After the step |
| --- | --- | --- |
| 0. A sign | A press on most controls changes nothing until the answer | After 150 ms the pressed control pulses until the answer, in every pattern |
| 1. Rows of a short list | The server computes every list | Nothing new. The page of a short list needs fewer bytes |
| 2. Choices, ticks, new and removed rows | A tick changes the box, and the page still says "1 left, 0 done". "Edit" on a row waits | The row, the count, the list and the editor change at once |
| 3. Each view for itself | One private field makes the whole page wait | Only the views that use the field wait |
| 4. New rows with a time | The row appears with the answer | The row appears at once. Its time can change by some seconds with the answer |
| 5. Handlers that read a whole list | "Clear completed" waits | It shows at once if the page holds the whole list |
| 6. Long lists: Topics, chats | Almost everything waits | Steps 2 to 5 work for the rows that are shown |

Steps 1 and 2 belong together: only both show a person something. A slow
connection makes every step more visible. With the server nearby, they save one
round trip and the server's own time.

## Why the page waits

There are four causes. A check list has the first three, so no single repair
helps it.

1. **The compiler** marks a handler as predicted only if it sets single fields
   of the pattern's own state (`event_prediction` in
   `runtime/core/compiler/src/lower/view.rs`). It must not read who acts, and
   must not read or write a row.
2. **The page has no rows of its lists.** It gets its own fields, the rows that
   those fields refer to, and finished views (`Demand::new` in
   `runtime/core/server/src/exec_core/demand.rs`). A handler that changes a row
   has nothing to run on. In a check list with two items, the first message holds
   one stored row, the page's own fields. Both items are only in finished views.
   On some pages even the page's own fields come as finished views
   (`projected_only`): one private field per person, one computed link, title or
   image, or one trusted control anywhere in the pattern is enough.
3. **The page draws single values only.** Where a prediction runs,
   `Scene::predict` copies the predicted holes and regions of one template into
   the confirmed page. It never changes a list.
4. **Pages with embedded patterns** draw no prediction of a stored value at all.
   `compose` in `runtime/core/exec/src/client/mod.rs` leaves that branch before
   the pending events run.

There is one exception to cause 2: `prediction_rows` sends a stored row of a
list that has an index and a fixed length, if every field of the row is already
on the page.

## How many controls each step covers

239 of 364 controls wait for the server today.

| What the handler needs | Controls | Ordinary page | Embedded patterns | Whole page finished |
| --- | ---: | ---: | ---: | ---: |
| Only fields of the page (all in Home, which checks who acts) | 17 | 0 | 0 | 17 |
| The row of the click, a new row, a removed row | 65 | 23 | 14 | 28 |
| The same, and the time or a random number | 9 | 3 | 1 | 5 |
| A whole list (`find`, `filter`, `length`, `for`) | 93 | 28 | 20 | 45 |
| A handler of the parent pattern | 6 | 0 | 4 | 2 |
| Trusted, only for the owner, a file: always the server | 49 | 4 | 28 | 17 |

The last three columns are an estimate from the sources. The server decides per
page at run time.

- Steps 1 and 2 cover at most 37 controls, and those only while their list is
  short. How many are in long lists is not counted yet.
- Step 3 is needed for the 97 controls in the last column that do not always need
  the server.
- Step 4 adds at most 4 on the first two kinds of page, and step 5 at most 48.
- 49 keep the sign of step 0 only.

## The steps

### 0. A sign without work by the author

If an event is still open after 150 ms and the page shows no result, the pressed
control pulses and gets `aria-busy`. The answer, a refusal or the end of the view
removes it. The rules are in the [client
specification](../specs/compiled-row-runtime/09-client-and-rendering.md) once
#11262 is merged. It costs 730 compressed bytes of TypeScript and nothing in the
browser module.

### 1. Send the rows of a short list

Today the server computes the views of a list and sends the result. Module 30
specifies the other way as an _input hold_ ([REPLICA-8 to
REPLICA-10](../specs/compiled-row-runtime/30-client-replica.md#holds)): the
server sends the rows that a view reads, and the browser computes the view. This
step takes that part of module 30, without the copy on the device.

The browser already evaluates each view whose rows have all arrived. Today only
the page's own fields arrive. So the server decides for a stored list whether
its rows go to the page, and then leaves out the finished views that read only
such rows. It sends rows if all of this holds:

- The person and the display may read every row and every field that the view
  reads. `Admission::admits` decides this, as for all rows sent for prediction
  (CLIENT-49).
- The list is short. The bound follows from the measurement of the drawing, and
  not from the number of bytes alone.
- The view reads no other space, wish or search.

If a later change breaks one of these conditions, the server sends finished views
from then on. Whether that may happen without a further rule is an open ruling of
REPLICA-10. For example, Ada and Ben share a list, and Ben's ticks show at once.
Ada adds an item that Ben may not read. Ben's page does not show it, but from
then on each tick waits for the server. Ben can notice the difference and
conclude that the list holds something withheld. This step waits for the ruling
and adds no refusal for the case.

### 2. Choices, ticks, new rows and removed rows

**Which handlers.** The compiler lets a handler be predicted if it reads and
writes the row of the click, adds a row, or removes a shown row. "Is this row
still in the list" and "who acts" are allowed, because the page knows both. That
includes `if (s.items.includes(item)) s.selection = item`, which changes only
this tab.

**Draw from the visible state.** Presence already does what is missing: the page
is composed from a copy of its rows with the pending entries applied
(`presence::preview`). The same copy takes all pending events, and the whole page
is composed from it, embedded patterns included. Then trusted places are put back
from the confirmed page. `Scene::predict` and its list of holes go away. Filters,
order, counts and rows then follow from the ordinary evaluation.

Drawing twice for each press costs time. Before `Scene::predict` is removed, the
smallest form of the new drawing is measured with 50 and with 1,000 rows. If a
press takes longer than 16 ms at 1,000 rows, this design changes or the bound of
step 1 is lower.

**A view that the server evaluates**, such as a search, keeps its confirmed rows
until the answer (CLIENT-49).

A smaller step without rows is possible: the browser removes a row from the
finished list, or keeps the ticked box. It is not planned. The box would be
ticked beside "1 left, 0 done", and it needs a second way of drawing that this
step removes again.

### 3. Decide for each view, not for the page

A private field or a computed link then makes only the views that use it finished
views. The other views of the page follow steps 1 and 2. It needs no new data
format, because a page can already mix both kinds. It does not depend on steps 4
and 5, and Home, Topics, FabriChat and the lunch poll are used every day, so it
comes before them. Their long lists still need step 6.

### 4. Time in a new row

The server gives an event its time from its own clock (SERVER-16). The page uses
its own clock for the prediction. The confirmed row replaces it. Two rules are
needed:

- If the handler ends with a `throw` in the browser after it read the time, the
  event is sent all the same, because the server's time can decide otherwise.
- A random number stays with the server. A dice roll must not show two results.

The verifier refuses such a plan today (`Predict` with `Time`), and CLIENT-50
says nothing about time. Both change in this step.

### 5. Handlers that read a whole list

The page must know whether it holds a list completely. After step 1 it does for a
short list. The server states it for each relation, and a handler that scans a
list which is not complete stops with "a row is missing" and waits for the
answer, as today. Without this, "Clear completed" could show a wrong count.

### 6. Long lists

Topics shows 50 rows of a list that can have thousands. For a shown row the
server adds the fields that the handlers of its controls and the computation of
the row read (support rows, CLIENT-49). The browser computes the row again and
changes the finished list: replaces it, removes it or adds a new one. Where the
order or the filter needs more, the list waits for the answer.

This is the largest piece of work here. It needs its own design with measurements
before code. The comments of a topic are not on the page before the topic is
open, so they come with the answer in any case.

## When the server decides otherwise

| Case | What the page does | Exists |
| --- | --- | --- |
| Refused | Takes the change and all changes that build on it back, and shows the reason | Yes (CLIENT-48) |
| Another order | Moves the element. Focus and text stay | Yes (CLIENT-33) |
| A filter hides the row | The prediction uses the same filter. If the server's rows differ, the row goes with the answer | With step 2 |
| The server created other rows | Rows are matched by the place that created them. The others are removed | Yes (CLIENT-46) |
| Somebody else changed the row | The handler runs again on the new row | Yes (CLIENT-45) |

A trusted place always shows confirmed values. A predicted row is no evidence of
its author: a view that asks for proof (`principalOf`) shows it only after the
answer.

## What may reach the page

Steps 0, 2, 4 and 5 send no row that an earlier step does not send. Steps 1 and 6
send rows and fields that the page does not show. Each needs the clearance of the
person and of the display, for the row and for all of its fields, also for a
field that the row lacks. A row that fails is left out without a message
(CLIENT-49), and a control that needs it waits as today.

## Bytes

First message of a page today, measured with the server of 89ba795313. The bytes
are those of the finished views and the page's own fields.

| Page | Finished views, measured | With gzip, measured | Rows instead, calculated |
| --- | ---: | ---: | ---: |
| Check list, 50 items | 45,555 | 4,363 | About 6,700 |
| Check list, 1,000 items | The page does not open | | About 137,000 |
| Topics, 50 topics | 13,616 | 2,998 | Step 6 |
| Topics, 1,000 topics, 50 shown | 13,736 | 2,997 | Step 6 |

The two middle columns are measured. The last column is calculated from the
encoding of a row with title, done and quantity, and not compressed. The check
list opens with 200 items and is refused with 300, because the server's
evaluation reaches a bound. That needs a repair of its own.

| Step | Browser module |
| --- | --- |
| 0 | 0, and about 700 bytes of TypeScript |
| 1 and 2 | One way to draw replaces another. Expected below 2 KB |
| 3 and 4 | Close to 0 |
| 5 | Below 1 KB |
| 6 | Unknown |

The limit of the module is 655,360 bytes, of which about 626,000 are used. The
figures for steps 1 to 5 are estimates.

## Open decisions

1. Should a new row look different until it is confirmed? The recommendation is
   no: only a refusal is shown. A page full of changing styles is harder to
   read, and refusals are rare. For example, a new item "Milk" appears in normal
   text. If the server refuses it, it goes away and the reason appears.
2. May the time of a new row change by some seconds with the answer? The
   recommendation is yes. Otherwise such a row waits. Only step 4 needs this.
3. Does the change from rows to finished views tell a person that a row is
   withheld? This is the open ruling of REPLICA-10. A review decides it before
   step 1 is built.

## How the counts were made

The compiler's CLIENT-50 notices for all 111 entries, 239 in total, of 364 event
bindings. A script then read the handler of each control and the functions it
calls with the TypeScript parser. It recognizes names, not types, so single
controls can be in the wrong row. An exact count needs a small Rust example that
reads the compiled plans. It is built before step 1, and also counts how many of
the lists are short.
