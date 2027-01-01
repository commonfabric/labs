# Look up the rows of a filtered list on a page

A page that shows `rows.filter((r) => r.room === current && r.open)` can
read one range of an index. Where no index serves the page, the time and
memory of opening it grow with the whole list. A press can load the same
list again. This plan extends the forms that an index can serve.

- [ ] Step 1: lists whose rows have references, records or arrays
- [x] Step 2: a filter without a window
- [x] Step 3: several tests in one filter
- [ ] Step 4: a test for the row itself
- [x] Step 5: a test for an absent field
- [ ] Step 6: a test for a field behind a reference
- [ ] Step 7: a page that reads one list in several ways

## What the patterns need

The survey for this plan covers 140 entries of `patterns/` and 199 queries
that read a stored list for a page. Five use an index in the survey. The
table groups the other 194 by the work each query needs.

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
   `verify/src/plan/lookup.rs` accepts records and arrays of scalars. A stored
   reference elsewhere in a row still prevents an indexed view of that list.
   Of the 31 filters that an index can serve, 11 read lists of scalars
   only, one reads a list with records, 14 read a list
   with references to rows, and 5 read a list with references to instances.

   Records and arrays of scalars need no other row, and neither does a
   reference to an instance, which the loader decodes from the row alone. A
   reference to a row does, also one inside a record or an array: the loader
   fails if the row that it names is not loaded. So the page also loads the rows
   that the selected rows name, and not those of the whole list. The labels of
   the reference and of the row that it names count as they do today.

   `sorted_window_for` needs constant bounds when a window is present.
   FabriChat's window grows with a value of the page. A directory lookup
   can read a per-space or per-user list. Each seek fixes both the owner
   and the partition before it orders or limits the rows.
2. **A filter without a window.** A final projection can draw the selected
   rows without a window when it does not need another scan. The evaluator
   presents the matches in input order. On a page with a scalar input
   and a filtered list, the server binds the input before reading the
   range. A configured root with per-user fields keeps its session so the
   viewer gets the stored values and their labels.
3. **Several tests.** One index key holds up to four distinct fields in the
   order the filter tests them. Consecutive filters contribute to the same
   key. `!row.deleted` compares with `false`. The evaluator runs the whole
   predicate, including conditions independent of the row. On a miss the
   server reads a row matching the longest available prefix in each class,
   so later conditions keep their labels. When a class cannot be observed
   through these rows the server reads the whole list. Both signs of zero
   share a key. A comparison with `NaN` uses the whole list.
4. **The row itself.** `rows.filter((r) => r === chosen)` reads one row by its
   identity. A row that was removed gives an empty list. No index compares
   anything here, so the label of the list's membership comes from the classes
   that the store keeps for each list, as it does for a window.
5. **An absent field.** An index keeps the rows without the field in a range of
   their own (CORE-91). A test for `undefined` seeks that range. A lookup of a
   present value skips it.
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
- The compiler can add a physical index without declaring the read. The
  server finds the matching key directly. The new filter forms stay out of
  `index_reads` and the CLI listing until deployed verifiers accept those
  declarations.
- A new declaration needs two releases. The first teaches verifiers to
  accept it. Once the published browser module and the deployed server
  accept it, the compiler can emit it.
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
