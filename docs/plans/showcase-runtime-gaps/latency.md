# Open a page within 300 ms, and show a press at once

Berni's goal of 25 December: a page of any showcase opens in less than 0.3 s, and every press feels instant. Neither is so
today. This file has the measurements, the causes, and the items 34 to 45 that repair them. Their status is in the table of
the [README](README.md).

`deno task bench-pages` measures both, and CI runs it on `main`. It also counts bytes, rows, transactions and syncs, which are the same on
a busy machine, and it records whether a press waits for the server. **Every item ends with new accepted counts** in
`runtime/client/bench/pages.work.json`, so that the gain cannot be lost unnoticed.

## Measured

`main` at `e9e0837d5d`, 14 showcase patterns with their real data, in Chrome on a Mac with a load of 85 to 200. So the
times are too high, and the counts are right.

**Correction of 25 December.** The tool of this first measurement attaches a debugger to the page and to its worker. That makes
a load slower, by 100 to 200 ms for its content. `deno task bench-pages` does not have this fault: it agrees with a Chrome that
nothing is attached to. With it, on the same busy Mac, the patterns that were installed from their source opened again in 166
to 661 ms (medians of only two loads): 8 of 15 pages within 300 ms, three in 306 to 354 ms, and bar-42, Two Sleeves, One
Paragraph and Line 4 in 359 to 661 ms. The figures for
loads below, and what items 34, 35 and 40 are expected to save, are therefore too high. Measure with `bench-pages` before you
build one of them. The figures for presses and for the server's work stay.

| | Goal | Range of the medians |
| - | - | - |
| Open again, content drawn | 300 ms | 300 to 1,350 ms |
| First opening after a start of the server | 300 ms | 370 to 7,500 ms |
| Press, first change | 50 ms | 5 to 39 ms where one part of the page changes at once, 83 to 762 ms elsewhere |
| Press, last change | 50 ms | 17 to 25 ms for "What if?", 83 to 916 ms elsewhere |
| Server's processor time for a press | 1.5 ms | 7 to 150 ms |

Of 44 presses, one is complete before the server answers ("What if?" in Nine Assumptions).

**Measured again on current `main`** (`ca9613eeaa`, 25 December) with `bench-pages`: patterns installed from their source, a load
of 40 to 100, medians of 7 or 9 rounds, in ms. "All" is the last change after a press.

| Page | Open again | First after a start | Press, first change | Press, all |
| - | -: | -: | -: | -: |
| Do You Know Anyone, notebook | 162 | 1,064 | 72 to 113 | 72 to 113 |
| Nine-Part Machine, box office | 166 | 1,102 | | |
| Shadow Line | 193 | 416 | 65 | 65 |
| Nine-Part Machine | 194 | 353 | 15 | 51 to 55 |
| One Paragraph | 198 | 279 | | |
| Do You Know Anyone | 202 | 472 | | |
| Oat Milk Court | 220 | 375 | | |
| Oven 2 | 221 | 383 | | |
| Nine Assumptions | 222 | 510 | | |
| bar-42 | 255 | 370 | 69 to 80 | 69 to 80 |
| Mika's Shop | 257 | 538 | 64 to 67 | 64 to 67 |
| Snowed at Christmas | 263 | 405 | 13 to 17 | 29 to 48 |
| Laundry Room | 273 | 404 | 15 | 78 to 82 |
| Cuttings | 282 | 1,059 | 183 to 197 | 183 to 197 |
| Line 4, blank network | **358** | 748 | 28 | 47 to 60 |
| Two Sleeves | **403** | 629 | 145 | 145 |
| Line 4 | **628** | 834 | 36 | 212 to 232 |

- 14 of 17 pages open again within 300 ms. After a start of the server, 1 of 17 does.
- The pages without presses need several people or a call before a press means something, so they were only opened.
- A busy machine makes everything two to four times slower: the presses of bar-42 took 177 to 199 ms a few minutes earlier.
- On the CI machine the three pages of the repository open in 115 to 149 ms, and their presses take 32 to 33 ms.

## Why a press waits

- **31 of 44:** the handler changes only this tab or this person's session, and the browser runs it at once. But for an
  instance that is not the root of its space, the server sends finished views without rows (`|| directory` in
  `core/server/src/exec_core/demand.rs:612`). The browser has nothing to compute the page from, and waits.
  Every one of the 31 changes a part that also reads a stored list or number.
- **4 (all of bar-42):** the button is in a child pattern and calls a verb of the parent. The compiler never predicts that
  (`core/compiler/src/lower/view.rs:646`).
- **7:** the handler reads or writes rows of a list, or needs a wish or a review.
- **1:** the handler is predicted, but nothing is drawn from it.
- **1** does not wait: it changes only copies of values of the session.

While it waits, the server computes the whole view again, whatever changed. That is 26% to 75% of its work for a press.

## Why a page opens late

Two Sleeves, opened again. The first number is the best of ten. All were measured with the debugger attached, so the order
of the steps is right and the times are too high.

| ms after the navigation | best | median | waits for |
| - | -: | -: | - |
| Script runs | 24 | 37 | cached file |
| Key storage open | 56 | 77 | check of a signature |
| Socket created | 155 | 310 | key storage |
| Server's challenge received | 228 | 577 | Chrome, longer after `history.replaceState` (item 34) |
| Worker ready | 333 | 703 | description of the page |
| First view received | 462 | 1,149 | server, 744 KB without compression |
| Content drawn | 630 | 1,346 | worker, which computes the page again |

## Items

Ordered by effect for the effort. Paths are relative to `runtime/`. Items 34 to 37 are small and depend on nothing.

### 34. The shell does not write the address before the content

**Fault.** On a page that has just opened, a socket opens later after `history.replaceState`. In a Chrome with no debugger, with 150
navigations each, the median is 24 ms without the call and 38 to 43 ms after it. (An earlier test with a debugger gave 86 to
109 ms.)
**Build.** Skip the call when it changes nothing. Otherwise make it after the first view is drawn. The id of a tab still
survives a reload.
**Expected.** About 20 ms. Whole loads vary too much on a busy machine to show it.
**Confirm.** No call before the first view. After a reload the tab keeps its choices. Back and forward work.

### 35. Socket, key storage and worker start at once

**Fault.** They wait for one another: `lib-shell/src/row/connection.ts:48`, `client/src/host/records.ts:23`,
`lib-shell/src/row/mount.ts:177`.
**Build.** Start all three with the script. The proof of the person's key is sent only after the server's signature is
verified. labs#11134 changes the same start code. Also find out why Chrome compiles the WebAssembly anew in each load.
**Expected.** Less than the first trial showed, because that had the debugger attached. Measure first.
**Confirm.** The worker and the socket are requested before the description of the page arrives. A server with a wrong
signature gets no proof.

### 36. Old history is trimmed after the answer, not before the event

**Fault.** Each event first trims up to two batches of outcomes older than 24 hours (`retain_outcomes`,
`core/server/src/directory/routing.rs:4230`). A press that only changes a session value then makes 5 to 8 transactions, each
with a sync. Without old history it makes none.
**Build.** Trim after the reply or when the space is idle, in one transaction. The 24 hours for a retry, the pins of branches
and of the outbox, and the bound of the WAL stay. A space that is always busy must still make progress.
**Confirm.** With old history, a session press makes 0 transactions and 0 syncs, and a press that stores something makes 1
and 1.

### 37. A plan from an older compiler is compiled again

**Fault.** A stored pattern does not profit from a better compiler. The same source, saved again, needs 65% fewer
instructions for a press in Nine Assumptions, 18% fewer in Two Sleeves and 14% fewer in One Paragraph.
**Build.** labs#11237 (draft) compiles refused and outdated plans again, but says "No plan is replaced for its age alone".
Extend it, with the same checks as an update. Not each newer compiler makes everything compile again: a line of
`PLAN_CHANGES` (`core/compiler/src/version.rs`) gets a mark when installed patterns are to have that change. #10885 probably
gave the savings above, which has to be counted first.
**Until then,** save the showcase patterns again after each update of the server.
**Confirm.** After an update of the server, a press needs as much work as in a fresh installation.

### 38. The rows of a short list go to the page

**Fault.** The cause of 31 of the 44 presses above.
**Build.** Step 1 of labs#11304, and before its other steps. That plan says that step 1 alone shows a person nothing new. From
reading the code, it completes these 31 presses, because their handlers run in the browser already. **Check that first** with
the reduced patterns `r1`, `r2` and `r3` in `cases/38-short-lists`.
**Waits for** the open ruling of REPLICA-10: may the server change from rows to finished views when somebody adds a row that
the person may not read?
**Confirm.** `r1`, `r2` and `r3` change before the first message arrives. Two states that differ only in a hidden value give the
same bytes.

### 39. A verb that a parent passes in can be predicted

**Fault.** The 4 presses of bar-42. Also, if one child gets a whole list, all children of the page become finished views
(`passes_collection`, `core/server/src/exec_core/demand.rs:138`).
**Build.** The compiler's test for a handler of the tab also applies to a handler that arrives as a verb. Only the children that
need it become finished views. Part of step 2 of labs#11304.
**Take care:** labs#10821 (draft) seems to turn every child of such a page into a finished view. That would remove the one
arrangement that is instant today, `r4` and `r11`.
**Confirm.** `r9` and `r10` change before the answer. bar-42 needs item 38 too.

### 40. The first view is drawn from the server's list of changes

**Fault.** `core/server/src/session/first_view.rs:118` sends `include_changes: false`, although CLIENT-59 specifies the list. So
the page waits until the worker has compiled its module and computed everything again.
**Build.** Send the list, accept it in `client/src/driver/engine.ts:154`, and allow it when the page holds plans
(`core/server/src/directory/application/bindings.rs`, near line 1844). The checks of labels on a first view stay. A press waits
for the worker.
**Expected.** 80 to 120 ms with the debugger attached, so probably less. Measure first. **Confirm.** The content is drawn without a reply of the worker.

### 41. The first message is smaller

**Fault.** 744 KB in Two Sleeves, 354 KB in bar-42, without compression. Gzip makes them 90 KB and 73 KB. The child views of Two
Sleeves hold 2,413 strings, of which 108 are different. A page that has the plans gets them again.
**Build.** Send each string once, let the client name the plans that it holds, and compress. At 15 Mbit/s compression alone
saves 150 to 350 ms.
**Take care:** when private data is compressed together with text that somebody else controls, the size can tell something about
the private data. This needs an answer in the specification before compression is built. The other two parts do not.
**Confirm.** Below 100 KB for each showcase.

### 42. Unchanged views and parts are not computed again

**Fault.** Each press and each opening computes the whole page. Of the work for a press, the page's own view, its parts and
their mounting take 75% in Line 4, 70% in bar-42, 59% in Nine Assumptions, 54% in Two Sleeves, 28% in Snowed at Christmas and
26% in One Paragraph.
**Build.** Keep the result of each view and part, with what it read: plan, positions of the inputs, session fields, clearance,
policy and time. Use it again for the next press, and for the next opening by the same reader. Code: `core/server/src/exec_core/window.rs:433`
and `:652`, `mounts.rs`, `core/exec/src/eval/invalidation.rs`. The result equals a full computation (VIEW-55), and lists keep
their form, which is why #10948 was reverted.
**First** count how many parts really change for each press. The percentages above are the most that this can save.
**Confirm.** The count of computed parts for each press follows the change and not the size of the page.

### 43. A finished view is checked once

**Fault.** Three passes check the same view (`core/exec/src/client/views.rs:1084` and `:1133`, `release.rs:250`, `projected.rs:186`).
They take 7% to 36% of the work for a press.
**Build.** One pass. Each byte that is sent still passes a check against the reader's present clearance. This is CFC code, so
`docs/development/cfc-spec-correspondence.md` applies.
**Confirm.** One check for each frame, and the existing tests of leaks.

### 44. A first opening does not open spaces one after another

**Fault.** A space closes after 30 s without a visitor. A page then opens each space that it needs in turn. In Cuttings, which reads
24 spaces, one `subscribe` takes 4.4 to 6.7 s of a first opening on a busy Mac. Per space, 37% of the time goes into the restore
record (`directory/restore.rs`), 28% into the store and 14% into decoding plans. On Linux one space takes 20 to 30 ms in total.
**Build.** Open them at the same time (labs#11366: 2.6 to 3.5 s on the same Mac). A benchmark page with 20 spaces then shows on
Linux whether checking a plan once for all spaces and keeping the restore records open is worth it. Revocations are still
read.
**Confirm.** Cuttings opens within 1 s after a start of the server. The number of opened stores is counted.

### 45. The shell asks once for what it needs after the content

**Fault.** After the content, the shell makes two resolves, two describes and five subscribes, mostly one after another
(`shell/src/row/panels.ts:393`, `entry.ts:685`). With a round trip of 30 ms that is 200 ms.
**Build.** One exchange. **Confirm.** At most two round trips after the content.

## What is enough for the goal

Computed, not measured:

- **Server on the same machine:** most pages are below 300 ms today. bar-42, Two Sleeves, One Paragraph and Line 4 need items
  40 and 42.
- **Server at 30 ms and 15 Mbit/s:** has to be computed again without the debugger. Items 35, 41 and 45 count more there.
- **Presses:** items 38 and 39 complete 35 of the 44 before the answer, and one is complete today. The other steps of labs#11304 cover most of the rest. A
  press that needs a review waits by design and shows that it waits (#11262).
- **Server's work for a press:** even with all items, the large pages probably miss 1.5 ms. Cheaper single evaluations are the
  subject of #11307 and #11214.

## For authors until then

A part that depends on a choice reacts at once if it is a child pattern that gets plain values and the session value, if its
button is bound in the parent, and if no child gets a whole list. Tested only with the reduced patterns `r4` and `r11`.
