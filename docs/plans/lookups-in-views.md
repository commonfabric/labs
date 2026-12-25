# Look up the rows of a filtered list on a page

A page that shows `rows.filter((r) => r.room === current)` reads every row of
the list, unless the filter has one of a few forms that an index can serve. The
time and the memory of opening such a page grow with the whole list and not with
the rows that match. A press can load the same list again, if the page also
shows instances of other patterns. This plan extends the forms.

- [ ] Step 1: lists whose rows have references, records or arrays
- [ ] Step 2: a filter without a window
- [ ] Step 3: several tests in one filter
- [ ] Step 4: a test for the row itself
- [ ] Step 5: a test for an absent field
- [ ] Step 6: a test for a field behind a reference
- [ ] Step 7: a page that reads one list in several ways

## What the patterns need

The 140 entries of `patterns/` compile to 199 queries that read a stored list
for a page. Five of them use an index. These are the other 194:

| Queries | Filter | What makes them faster |
| --- | --- | --- |
| 72 | None. The page shows a value from the whole list, such as a count or a sum | Totals that a change updates |
| 48 | None. The page draws every row | A window on the page. Without one it gets slower as the list grows, whatever the server does |
| 20 | None. The list is the other side of a join | Joins |
| 1 | A text search | The search index |
| 36 | Compares fields or rows with values of the page | This plan, for 31 of them |
| 17 | Reads another list, or calls a function | Joins for the first. Nothing here for the second |

So this plan is not the general answer to slow pages. Two changes come before
it, because they reach more pages: decoded rows that stay in memory between
requests, for every list that is read whole, and totals that a change updates.
Of the lists on these pages, 44 in 31 entries are drawn whole, and 3 have a
window.

This plan matters for the lists that grow without a limit and are read in parts:
the messages of a chat, the comments of a topic, the pieces of a Home. These are
the forms of the 36 queries:

| Queries | Filter | Patterns | Steps |
| --- | --- | --- | --- |
| 13 | A field is equal to a value or absent, or the row is a certain one | FabriChat (11), Home (2) | 1 to 5 |
| 9 | A condition that reads no row, such as `viewer === state.owner`, alone or beside an equal test | Battleship, Home protocols, Proposals | 3 |
| 6 | A field of a row that the list refers to, such as `row.topic.number === n` | Topics | 1 and 6 |
| 3 | `!row.deleted` | FabriChat's manager | 3 |
| 5 | "Or" between tests, or `!==` | Budgets and a test | None |

The entries that read a filtered list mostly read it more than once: FabriChat's
page reads `messages` eight times. The server then loads the whole list,
whatever index each query has. So the messages of a chat need steps 1 to 5 and
step 7 before a page gets faster.

PLAN-101 already asks for an index for a filter by equality in a view. Steps 6
and 18 of [the features plan](language-and-runtime-features.md) cover lookups in
handlers and the key of an absent field. This plan covers the filters of views.

## Steps

1. **Lists with references, records or arrays.** `plain_columns` in
   `exec/src/eval/indexed.rs` refuses an index if any field of the list holds
   one of these, also a field that the filter does not read. Only the fields in
   the index key have to be scalars. Of the 31 filters that an index can serve,
   11 read lists of scalars only, one reads a list with records, 14 read a list
   with references to rows, and 5 read a list with references to instances.

   Records and arrays of scalars need no other row, and neither does a
   reference to an instance, which the loader decodes from the row alone. A
   reference to a row does, also one inside a record or an array: the loader
   fails if the row that it names is not loaded. So the page also loads the rows
   that the selected rows name, and not those of the whole list. The labels of the reference and of the row that it names count as they
   do today.

   `sorted_window_for` has two more limits. It needs a window with constant
   bounds, and FabriChat's window grows with a value of the page. It also
   refuses a list that each person has for themselves, as the rooms of
   FabriChat's manager are.
2. **A filter without a window.** `row_lookup` in the verifier accepts a final
   projection only behind a window, and `sorted_window_for` in the server
   accepts none. The projection cannot change which rows the filter selects, so
   the window is not needed. The two parts of a `concat` are two lookups.
3. **Several tests.** `equality` accepts one comparison. The index key gets one
   column for each test. The order of the tests does not matter, and two filters
   after each other count as one. `!row.deleted` compares with `false`. A
   condition that reads no row is computed first. If it is false, the page reads
   no row, and the result carries the label of the condition.
4. **The row itself.** `rows.filter((r) => r === chosen)` reads one row by its
   identity. A row that was removed gives an empty list. No index compares
   anything here, so the label of the list's membership comes from the classes
   that the store keeps for each list, as it does for a window.
5. **An absent field.** An index keeps the rows without the field in a range of
   their own (CORE-91). `equality` has to accept the test and seek that range. A
   lookup of a value goes on to skip them.
6. **A field behind a reference.** `reference_lookup` in the verifier accepts
   such a filter for a number and one required reference. The page then looks up
   the row that is referred to, and the rows that refer to it by the inverse
   index of STORE-6.
7. **Several uses.** A page loads for each use of a list the rows that this use
   needs, and the rows that these refer to. It loads the whole list only if one
   use needs it whole. The server keeps a row once, however many uses need it.
   Another list beside the filtered one, such as the reactions beside the
   messages, is loaded as it is today.

## Conditions

- The rows, their order, their labels and the refusals are those of a full read
  (VIEW-8). That a list has no more rows depends on the labels that the index
  compared, also for rows that the page does not load. A server with
  `CF_CHECK_LOADS=1` compares each reduced read with a full one. The tests of a
  step run with it before the merge, with a private field in the filter.
- Each step reports the rows that an opening and a press read, with 100 and with
  10,000 rows in the list, without `CF_CHECK_LOADS`.
- The compiler and the verifier decide with the same function, so a form that
  the verifier accepts would be written at once. A step that adds a form
  therefore lands in two releases. In the first the function accepts the form,
  and the compiler has a separate check that leaves it out. The second removes
  that check, once the published browser module and the deployed server accept
  the form.
- A new index makes each insertion write one more key. The second release of a
  step names the patterns that get an index.

## Without this plan

FabriChat could keep the first messages of threads in a list of their own. That
gives one page an index and leaves the other patterns as they are, so it is a
stopgap at most.

## How the counts were made

The entries are those of `97bc3ffa96`, compiled with a compiler from
`589f685b46`. A query counts where a view that a template shows reads a relation
that holds a stored list. The entries without such a query are not in the
tables. The forms of the 36 filters come from the patterns' sources, and those
of the others from the compiled queries. A query that reads two lists counts
once for each.
