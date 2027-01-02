---
status: historical
created: 2027-01-02
archived: 2027-01-02
reason: "Notes that an author or a tester took while the learning examples were built."
---

# Notes on a list inside a list

Written for `practice/day-plan` and `practice/moving-boxes`. Each line of the
table was compiled from a source of its own. Lines that say "tested" also passed a
`cf test` that pressed a button in each row, and the lines about parts passed a
test that opened the page, which does not look into parts. In the browser, the two
practice patterns show the forms "choose among lists" and "a part for each row".

### What can stand inside what, in a view

Kind: documentation, missing feature. Severity: blocks. Checked: run.

An "outer value" is the row or the element of the outer `map`, one of its fields,
or a constant made from it in the callback.

The rule: a list of rows inside another list cannot read an outer value, neither
in its `filter`, nor in the elements of its `map`, nor in an event there. It makes
no difference which kind the outer list has. An inner list that is written out in
the source can read outer values in its elements and events, if it is mapped
directly. `filter` and `toSorted` on such a list are refused in a view, also
without an outer value (D).

| Inside a `map` over any list | Result |
| --- | --- |
| `{s.tasks.map((t) => <p>{t.name}</p>)}`, no outer value used | compiles |
| `{s.tasks.filter((t) => t.part === part).map(…)}`, `part` from a fixed list | refused, A |
| `{s.tasks.filter((t) => t.group === group).map(…)}`, `group` a stored row | refused, A |
| The same with a field, `t.part === group.title` | refused, A |
| The same after `const inside = s.tasks.filter(…)` in the outer callback | refused, A |
| The same with records that carry the outer value, `.map((t) => ({ t, part }))` | refused, A |
| `{s.tasks.map((t) => t.part === part && <p>…</p>)}` | refused, A |
| `{s.tasks.map((t) => <button onClick={() => move({ t, part })} />)}` | refused, A |
| `{[1, 2, 3].map((n) => …)}`, which uses the outer row or element | tested |
| `{[0, 1, 2].map((n) => { const t = s.tasks.filter((t) => t.group === group).at(n); return t !== undefined && …; })}` | tested, shows at most three |
| `const t = s.tasks.find((t) => t.group === group)`, one element | tested |
| `s.tasks.filter((t) => t.group === group).length`, or `.map((t) => t.name).join(", ")`, as text | compiles |
| `{(part === "Morning" ? morning : evening).map(…)}`, both lists made above the outer list | tested, for outer lists that are fixed, stored, sorted, computed or `string[]` |
| `{row.tags.map(…)}`, with `tags: string[]` in the row, also `(row.tags ?? [])` | refused, B |
| `{entry.rows.map(…)}`, with the inner list built into a computed outer list | refused, B |
| `{(groups.get(part) ?? []).map(…)}`, with a `Map` filled above | refused, B |
| `{inPart(s.tasks, part).map(…)}`, a function that returns the rows | refused, C |
| `{[1, 2, 3].filter(…).map(…)}` | refused, D |
| `<Part part={part} tasks={s.tasks} />`, which filters inside | compiles |

The messages:

- A: ``cannot capture `part` here because it is not a scalar literal. You can
  compute it inside the callback, read it from state in a `map` or `filter`, or
  bind a constant scalar. A comparator reads only its two arguments.``
- B: `expected a list pipeline`
- C: `unsupported list source`
- D: `A keyed JSX list needs row identity. Array literal elements have none. Map a
  stored collection or a query over one, or map a fixed literal directly without
  filtering or sorting it.`

Five readers who did not know the language met A or B. Two of them lost nine runs
or more on it. None of the three advices in A helps: a value computed in the outer
callback and a `const` with the outer value are refused with the same message. The
message should say: "A list inside a list cannot use the row around it. Make a
pattern for the row, and pass it the row and the whole list." "Write a compiled
pattern" shows `notes.filter((n) => n.lesson === lesson)` without the limit, and
has no example of rows inside rows.

### What a part takes

Kind: documentation. Severity: costs time. Checked: run.

`One` is a pattern that is used as an element, `{list.map((x) => <One … />)}`.

| Attribute | Result |
| --- | --- |
| An element of a fixed list, a field of a row, a text from a `string[]` | compiles |
| A stored row, or a reference in a row (`task.group`, after a check for `undefined`) | compiles |
| A field of a computed list | compiles |
| A whole stored list, `tasks={s.tasks}` | compiles |
| A list of texts of the row, `tags={row.tags ?? []}`, or `names={s.tasks.filter(…).map((t) => t.name)}` | compiles, and the part can `map` it |
| A filtered list of rows, `tasks={s.tasks.filter(…)}`, also as `readonly Task[]` | refused, E |
| A list of records made from rows | refused, E |
| The part gets the row, and maps its field: `{(p.task.tags ?? []).map(…)}` | refused, B |
| The same part written twice in one view | refused, `indistinguishable applications, use separate declarations` |

E: `a view passes a stored collection here. To give an instance rows of its own,
create it in a handler.` It does not say that the whole list may be passed.

A part solves one level. Inside the part, a list inside a list has the same limit
again, so the riders in the cars of a day need a part for the day and another one
for the car. That compiles, and it works in a browser (`vp9.md`).

### When to use which form

- A few fixed groups: store the groups as starting rows, make one filtered list
  for each group above the view, and choose among the lists in the outer callback by
  a field of the group. The inner row reads its own field (`task.part`) in place of
  the outer row. Level 2. `practice/day-plan`. A test can press the buttons. A
  written-out list of groups also works, but only with little in each group.
- Groups that people add: a part for each group. Level 6. `practice/moving-boxes`.
- At most a few rows in a group: a fixed list of places with `.at(n)`.
- Only names: one text with `.join(", ")`.

07 chooses one group with a value of the state, which also works.

### `work budget exhausted` counts the copies that a fixed list makes

Kind: documentation, surprise. Severity: costs time. Checked: run, and the source
read.

`main.tsx:1:1 work budget exhausted` is a limit of the compiler and not of the
page. The compiler counts its own work: the size of the source, the syntax nodes,
and the work of turning each expression into a plan (`limits.rs`, 8 Mi units). For
a list that is written out in the source, it compiles the callback again for each
element. A fixed list in a fixed list multiplies: 5 days with 3 places and 6 seats
are 90 copies of a seat. For a stored list it compiles the callback once, however
many rows there are. That is why the message disappeared when the five weekdays
became rows.

The longest fixed list that compiled, in a page with nothing else:

| Callback | Elements |
| --- | --- |
| `<p>{n}</p>` | 1,364, then another limit, `SizeLimit` |
| `<One part={n} tasks={s.tasks} press={press} />` | 1,364, the same limit |
| a count of the rows with this `n` | 166 |
| a choice among three lists, with a checkbox for each row | 149 |
| a `find` and a checkbox | 68 |
| a fixed list of 4 places inside, each with `.at(k)` and a checkbox | 12, so 48 copies |
| the same 4 places inside a stored list | the places can be 51, and the days do not count |

So a part and stored groups both help against this limit. The message could name
the list that made the most copies. Its place, `1:1`, tells nothing, and with
several files it can name one that has nothing to do with it.

### `14-week-of-meals` is close to the compiler's budget

Kind: surprise. Severity: costs time for those who copy it. Checked: run.

Readers build a week from 14, whose seven evenings are a written-out list. I added
content to copies until `work budget exhausted` came. A "seat" is an entry of a
fixed list that finds one stored row with `.at(n)` and shows a button for it.

| Added | Largest number that compiled |
| --- | --- |
| 14: seats in each evening | 4 |
| 14: plain buttons in each evening | 13 |
| 14: more evenings as they are | 19 |
| `day-plan` with written-out headings: seats under each heading | 12 |
| `day-plan` with stored headings: seats under each heading | 41 |
| `day-plan` with written-out headings: plain buttons under each heading | 56 |
| `day-plan` with stored headings: plain buttons under each heading | 179 |

So a week with a car of five seats on each day does not fit into the form of 14. 14
itself compiles and needs no change for its own purpose. Somebody who adds a list to
each evening has to store the evenings as rows first.

### A part inside a list that a condition chooses is refused

Kind: bug, or a missing feature with an unclear message. Severity: costs time.
Checked: run.

The form of `day-plan` chooses a list with a condition. A part as the content of
such a list does not compile, even without any outer list:

```text
const Item = pattern((p: PatternState<{ task: Task }>) => ({ [UI]: <i>{p.task.name}</i> }));
…
const am = s.tasks.filter((t) => t.part === "morning");
const pm = s.tasks.filter((t) => t.part === "noon");
…
{(s.open === "morning" ? am : pm).map((t) => <Item task={t} />)}
```

```text
missing child application site
```

The message is the same inside a list of stored rows. Inside a written-out list it
is another one, which a reader met:

```text
{["morning", "noon"].map((part) => (
  <div>{(part === "morning" ? am : pm).map((t) => <Item task={t} />)}</div>
))}
```

```text
duplicate mounted child position
```

The written-out list is not the cause. `{[1, 2].map((n) => <div>{s.tasks.map((t) =>
<Item task={t} />)}</div>)}` compiles, and so does a list of stored rows in place of
the numbers. Plain elements in the chosen list compile too. What works with a part is
the condition around the two lists, in a written-out and in a stored outer list:

```text
{group.title === "morning"
  ? am.map((t) => <Item task={t} />)
  : pm.map((t) => <Item task={t} />)}
```

### A part's list is not in the numbers of `cf test`

Kind: surprise. Severity: small. Checked: run.

`pattern-tests.md` says that a test does not draw the parts of a page, so a test with many rows does not show
whether the parts still open. `moving-boxes` was therefore filled on a server. It
opened with 1,207 things in 154 boxes. An export with one text for each box,
`s.things.filter((thing) => thing.box === box.number).map((thing) => thing.name).join(", ")`,
was refused with `query refused: Limit` at 480 things in 60 boxes, and worked with
320 in 40. The pattern has no such export now. `day-plan` opened with 406 tasks on
the server, and with 800 in a test.
