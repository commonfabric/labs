# Reading list test map

[Reading Item Detail](reading-item-detail.tsx) works independently. The
[reading list](../../../patterns/examples/reading-list/reading-list.test.tsx)
still needs instance creation in a handler, editing through a reference and
navigation. Its 39 assertion steps remain open. See the
[batch report](../PART2-REPORT-examples-b.md).

The [editor test](reading-item-detail.test.tsx) covers every assertion of
[the original editor test](../../../patterns/examples/reading-list/reading-item-detail.test.tsx)
in order.

| Original steps | Native case | Observations                                                  |
| -------------- | ----------- | ------------------------------------------------------------- |
| 1–6            | `progress`  | Test Book, Test Author, book, want, no rating and empty notes |
| 7–8            | `progress`  | Reading and finished                                          |
| 9–11           | `progress`  | Five stars, three stars and no rating                         |
| 12–14          | `progress`  | Full initial notes, replacement text and empty notes          |
| 15–16          | `progress`  | Return to want and move to abandoned                          |

`form` drives all seven rendered fields, checks shared edits and requires policy
refusals for all three verbs from a reader. `seeded` distinguishes zero from
absence and exercises invalid choices. `excerpt` checks the 150-character
summary boundary, full notes, and the latest completion time.

## Creation and clearing

The native runner refuses omitted optional scalar inputs at setup. Supply
`ratings: [5]` and `completions: [123]` to seed a rating and completion time.
Both lists default to empty. The editor exposes their last values as scalar
`rating` and `finishedAt`, or `undefined` when absent. Each rating edit replaces
the selection. Sending `{}` to `setRating` clears it (LANG-96–98). The runner
also rejects a literal union at creation, so the editor checks type and status
strings against the original choices.
