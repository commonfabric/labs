# Show a change before the server answers

On most pages a tick, a new row or a removed row shows only when the server has
answered. This plan shows it at once, in steps that are useful one by one. The
counts come from the sources of all 111 entries in `patterns/`, and the last
section says how they were made.

- [ ] Step 0: a sign on a control that waits
      ([#11262](https://github.com/commonfabric/labs/pull/11262))
- [ ] Steps 1 and 2 together, after an exact count and a measurement of the
      drawing
- [ ] Step 5, first part: decide for each view
- [ ] Step 3: time in a new row
- [ ] Step 4: handlers that read a whole list
- [ ] Step 5, second part: support rows, with a design of its own

## What a person sees

| Step | Today | After the step |
| --- | --- | --- |
| 0. A sign | A press on most controls changes nothing until the answer | After 150 ms the pressed control pulses until the answer, in every pattern |
| 1. Choices in this tab | "Edit" on a row of a check list waits | The editor opens at once |
| 2. Ticks, new and removed rows on simple pages | A tick changes the box, and the page still says "1 left, 0 done" | The row, the count and the list change at once |
| 3. New rows with a time | The row appears with the answer | The row appears at once. Its time can change by some seconds with the answer |
| 4. Handlers that read a whole list | "Clear completed" waits | It shows at once where the page holds the whole list |
| 5. Home, Topics, FabriChat, lunch poll | Almost everything waits | Steps 1 to 4 work there too, for rows that are shown |

A slow connection makes every step more visible. With the server nearby, steps 1
to 5 save one round trip and the server's own time.

## Why the page waits

There are four causes.

1. **The compiler** marks a handler as predicted only if it sets single fields
   of the pattern's own state (`event_prediction` in
   `runtime/core/compiler/src/lower/view.rs`). It must not read who acts, and
   must not read or write a row.
2. **Finished views.** For some pages the server sends computed output and no
   rows (`projected_only` in `runtime/core/server/src/exec_core/demand.rs`). One
   private field per person, one computed link, title or image, or one trusted
   control anywhere in the pattern is enough for the whole page.
3. **The page draws single values only.** Where a prediction runs,
   `Scene::predict` copies the predicted holes and regions of one template into
   the confirmed page. It never changes a list. So a handler that creates a row
   would show nothing, even if causes 1 and 2 did not exist.
4. **Pages with embedded patterns** draw no prediction of a stored value at all.
   `compose` in `runtime/core/exec/src/client/mod.rs` leaves that branch before
   the pending events run.

`prediction_windows` helps only with finished views of a list that has an index
and a fixed length. It sends a stored row only if every field of it is already
on the page.

## How many controls each step covers

239 of 364 controls wait for the server today.

| What the handler needs | Controls | Page holds rows | Embedded patterns | Finished view |
| --- | ---: | ---: | ---: | ---: |
| Only fields of the page (all in Home, which checks who acts) | 17 | 0 | 0 | 17 |
| The row of the click, a new row, a removed row | 65 | 23 | 14 | 28 |
| The same, and the time or a random number | 9 | 3 | 1 | 5 |
| A whole list (`find`, `filter`, `length`, `for`) | 93 | 28 | 20 | 45 |
| A handler of the parent pattern | 6 | 0 | 4 | 2 |
| Trusted, only for the owner, a file: always the server | 49 | 4 | 28 | 17 |

The last three columns are an estimate from the sources. The server decides per
page at run time.

- Steps 1 and 2 cover up to 37 controls, and with step 3 up to 41.
- Step 4 adds up to 48.
- Step 5 is needed for 95 more, among them almost all in Home and FabriChat.
- 49 keep the sign of step 0 only.

## The steps

### 0. A sign without work by the author

If an event is still open after 150 ms and the page shows no result, the pressed
control pulses and gets `aria-busy`. The answer, a refusal or the end of the view
removes it. The rules are in the [client
specification](../specs/compiled-row-runtime/09-client-and-rendering.md) once
#11262 is merged. It costs 730 compressed bytes of TypeScript and nothing in the
browser module.

### 1. Choices in this tab

`if (s.items.includes(item)) s.selection = item` changes only this tab. It
waits, because the handler also reads the shared list. The browser already runs
it, to have the value when the answer comes, and shows nothing.

- The compiler lets such a handler be predicted if its reads of shared rows are
  only "is this shown row still in the list" and "who acts".
- The page draws the result as in step 2, because the choice can change a list.

In Topics the choice itself is stored at once, and typed letters show at once.
The page to the right waits, because the whole page is a finished view: the
browser may replace an exact copy of a field there, not a value computed from
it. One private field per person (`shown`) causes that. So Topics needs step 5.
Its comments are not on the page before the topic is open, so they come with the
answer in any case.

### 2. Ticks, new rows and removed rows

**Draw from the visible state.** Presence already does what is missing: the page
is composed from a copy of its rows with the pending entries applied
(`presence::preview`). The same copy takes all pending events, and the whole
page is composed from it, embedded patterns included. Then trusted places are
put back from the confirmed page. `Scene::predict` and its list of holes go
away. Filters, order, counts and rows then follow from the ordinary evaluation.

Drawing twice for each press costs time. Before `Scene::predict` is removed, the
smallest form of the new drawing is measured with 50 and with 1,000 rows. If a
press takes longer than 16 ms at 1,000 rows, this design changes.

**A field that is being edited.** A predicted write to a plain `input` or
`textarea` must not replace text that a person is typing. The browser protects
only `cf-input` and `cf-textarea` today, so that protection comes first.

**Which handlers.** Those that read and write the row of the click, add a row or
remove a shown row. Reading who acts is allowed, because the page knows it.

**A view that the server evaluates**, such as a search, keeps its confirmed rows
until the answer (CLIENT-49).

### 3. Time in a new row

The server gives an event its time from its own clock (SERVER-16). The page uses
its own clock for the prediction. The confirmed row replaces it. Two rules are
needed:

- If the handler ends with a `throw` in the browser after it read the time, the
  event is sent all the same, because the server's time can decide otherwise.
- A random number stays with the server. A dice roll must not show two results.

The verifier refuses such a plan today (`Predict` with `Time`), and CLIENT-50
says nothing about time. Both change in this step.

### 4. Handlers that read a whole list

The page must know whether it holds a list completely. It does where the browser
evaluates the list itself. The server states it for each relation, and a handler
that scans a list which is not complete stops with "a row is missing" and waits
for the answer, as today. Without this, "Clear completed" could show a wrong
count.

### 5. Pages with finished views

Two parts, in this order:

1. **Decide for each view, not for the page.** A private field or a link then
   makes only the views that use it finished views. The others stay with the
   browser. This removes the cause for many pages and needs no new data format.
2. **Support rows for what is left** (CLIENT-49). For a shown row the server
   adds the fields that the handlers of its controls and the computation of the
   row read, if they are not on the page yet. The browser computes the row again
   and changes the finished list: replaces it, removes it or adds a new one.
   Where the order or the filter needs more, the list waits for the answer.

The first part comes before steps 3 and 4 if it does not depend on them, because
Home, Topics, FabriChat and the lunch poll are used every day. The second part
is the largest piece of work here. It needs its own design with measurements
before code.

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

Steps 0 to 4 send no row that is not sent today. In step 5 each added field
needs the clearance of the person and of the display, like a shown field. If one
is withheld, the server sends none of the added fields of that row, and the page
waits as it does for any other missing row. The page learns nothing from the
difference, because it already learns that from the wait.

That last sentence is an assumption. It needs a review for step 5: a control
that waits on one row and not on another can tell that a hidden field exists.

## Bytes

| Step | Browser module | Each page |
| --- | --- | --- |
| 0 | 0, and 730 bytes of TypeScript | 0 |
| 1 and 2 | One way to draw replaces another. Expected below 2 KB | 0 |
| 3 | Close to 0 | 0 |
| 4 | Below 1 KB | A few bytes for each list |
| 5 | Unknown | At most the unseen fields of the shown rows |

The limit of the module is 655,360 bytes, of which about 626,000 are used. The
figures for steps 1 to 5 are estimates.

## Open decisions

1. Should a new row look different until it is confirmed? The recommendation is
   no: only a refusal is shown. A page full of changing styles is harder to
   read, and refusals are rare. For example, a new item "Milk" appears in normal
   text. If the server refuses it, it goes away and the reason appears.
2. May the time of a new row change by some seconds with the answer? The
   recommendation is yes. Otherwise such a row waits. Only step 3 needs this.
3. Does the second part of step 5 tell a person that a hidden field exists? A
   review decides this before that part is designed.

## How the counts were made

The compiler's CLIENT-50 notices for all 111 entries, 239 in total, of 364 event
bindings. A script then read the handler of each control and the functions it
calls with the TypeScript parser. It recognizes names, not types, so single
controls can be in the wrong row. An exact count needs a small Rust example that
reads the compiled plans. It is the first thing to build for steps 1 and 2.
