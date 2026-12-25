# Look up the rows of a filtered list on a page

A page that shows `rows.filter((r) => r.room === current)` reads every row of
the list, unless the filter has one of a few forms that an index can serve. The
time and the memory of opening such a page grow with the whole list and not with
the rows that match. A press on a page that the directory serves can load the
same list again. This plan extends the forms.

- [ ] Step 1: a filter without a window
- [ ] Step 2: several equal tests in one filter
- [ ] Step 3: a test for the row itself
- [ ] Step 4: a test for an absent field
- [ ] Step 5: rows of another list beside the filtered ones
- [ ] Step 6: a page that reads one list in several ways

## What the patterns need

The 140 entries of `patterns/` compile to 199 queries that read a stored list
for a page. Five of them use an index. These are the other 194:

| Queries | Filter | What makes them faster |
| --- | --- | --- |
| 72 | None. The page shows a value from the whole list, such as a count or a sum | Totals that a change updates |
| 48 | None. The page draws every row | A window on the page. Without one it gets slower as the list grows, whatever the server does |
| 20 | None. The list is the other side of a join | Joins |
| 1 | None, with a window that no index serves | An index for that order |
| 36 | Equal, absent or the row itself | This plan |
| 17 | Reads another list, or calls a function | Joins for the first. Nothing here for the second |

So this plan is not the general answer to slow pages. Two changes come before
it, because they reach more pages: decoded rows that stay in memory between
requests, for every list that is read whole, and totals that a change updates.
Of the lists on these pages, 44 in 31 entries are drawn whole, and 3 have a
window.

This plan matters for the lists that grow without a limit and are read in parts:
the messages of a chat, the comments of a topic, the pieces of a Home. The 36
queries are in 15 entries, 9 of them in FabriChat's page and 6 in Topics.

A query needs every form that its filter uses. The table counts the queries that
have all of theirs after each step:

| After step | Queries | Entries | New among them |
| --- | --- | --- | --- |
| 1 | 9 | 6 | The members of a room, the pieces and offers of a Home |
| 2 | 12 | 7 | The shared pieces of a Home |
| 3 | 19 | 10 | One proposal, one room of the FabriChat manager |
| 4 | 29 | 10 | The messages of a room, the comments and links of a topic |
| 5 | 36 | 15 | Messages with their reactions, budgets |

Step 6 multiplies the others. In 12 of the 15 entries the page reads the
filtered list more than once: FabriChat reads `messages` eight times. The server
then loads the whole list, whatever index each query has.

## Steps

1. **A filter without a window.** `row_lookup` in the verifier accepts a final
   projection only behind a window. The projection cannot change which rows the
   filter selects, so the window is not needed.
2. **Several equal tests.** `equality` accepts one comparison. The index key
   gets one column for each test, as the lookup of a handler has (LANG-126). The
   order of the tests does not matter, and two filters after each other count as
   one.
3. **The row itself.** `rows.filter((r) => r === chosen)` reads one row by its
   identity. A row that was removed gives an empty list.
4. **An absent field.** An index stores no key for a row whose field is absent.
   It has to store one, and that key must differ from `null` and from every
   value. A handler's lookup keeps its meaning: a row without the field does not
   match a value.
5. **Another list beside it.** The query of FabriChat's messages also reads the
   reactions. The filtered list is still one chain, and the other list is loaded
   as it is today.
6. **Several uses.** A page loads for each use of a list the rows that this use
   needs. It loads the whole list only if one use needs it whole. The server
   keeps a row once, however many uses need it.

## Conditions

- The rows, their order and their labels are those of a full read (VIEW-8). That
  a list has no more rows depends on the labels that the index compared, also
  for rows that the page does not load. A comparison with a full read runs in
  the tests with `CF_CHECK_LOADS=1`, with a private field in the filter.
- Each step reports the rows that an opening and a press read, with 100 and with
  10,000 rows in the list.
- The compiler and the verifier decide with the same function. Each step
  therefore lands in two releases. The first lets the verifier accept the form,
  and the compiler does not write it. The second lets the compiler write it,
  once the published browser module and the deployed server accept it.
- A new index makes each insertion write one more key. The second release of a
  step names the patterns that get an index.

## Without this plan

FabriChat could keep the first messages of threads in a list of their own. That
gives one page an index and leaves the other patterns as they are, so it is a
stopgap at most.

## How the counts were made

The entries are those of `97bc3ffa96`, compiled with a compiler from
`589f685b46`. A query counts where a view that a
template shows reads a relation that holds a stored list. The forms come from
the operations of the compiled filter. A query that reads two lists counts once
for each.
