---
status: historical
created: 2027-01-02
archived: 2027-01-02
reason: "Notes that an author or a tester took while the learning examples were built."
---

# Notes from the practice pattern flat-hunt (level 8)

### One secret for each row: an instance with a role, or a list that nobody is shown

Kind: documentation. Severity: blocks a promise. Checked: run on a server, as owner,
writer, reader and somebody without access.

Two people who did not know the language had each written this page. Everybody rates a
flat, and the ratings of that flat open when the last one is in.

- A: an instance for each flat, with `stars: Confidential<number, readonly
  [UserRole<"readers">]>` and an input `readers` that the last rating fills.
- B: one plain list `ballots` that no view, no export and no handler behind a button
  reads. A handler that `once` calls copies the ratings to a public list.

To find a rating in what a browser receives, the handlers took numbers such as
3.14159 in a copy, and the frames of each WebSocket were searched for its bytes and
its digits. In B, the browser of the person who gave it received it, and nobody else's did.

| Before the ratings open | A | B |
| --- | --- | --- |
| `cf read` by the owner, a writer, a reader | refused | no such export |
| `cf describe` | names the list and its readers | does not name the list |
| WebSocket frames of the others | nothing | nothing, also while somebody rated |
| `cf bind` by the writer who saved the flat | opens the ratings for them | refused (`role`) |
| `cf bind` by an owner | opens them, and the page can warn | refused (`invalid`) |
| The last person undoes the rating after reading the others | closes again, and they can rate anew | the ratings stay open |
| `cf save` of a version that shows them, by a writer | not tried | refused |
| `cf save` of a version that shows them, by an owner | not tried | works, and nothing tells |

`flat-hunt` is B. It is shorter too, `cf test` can run all of its events, and it makes no
instances. Its weakness is that no label holds if somebody exports the list by mistake.
`compiled.md` names no label for a value that only the program itself may read, and I did
not try to build one.

`compiled.md` describes the label and not this design, which both writers looked for. The
only description is in the README of `patterns/showcase/oat-milk-court`. A section "Keep a
value closed until a condition holds" could show B, and say when a label is better.

Confirmed by a second run for B, with two additions (`vp10.md`): `read_row` of `cf
session` shows a closed row to any member who has its address, and an owner can read
the list in a version that is saved only on a branch.

### `cf undo` of the event that opens something closes it again

Kind: documentation. Severity: blocks a promise. Checked: run.

If the last rating also opens the ratings, its sender reads the others, undoes that one
event, and rates again. If `once` sends the opening as an event of its own, the undo takes
back only the rating, and the open copy stays. This is a use of `once` that the guide does
not name.

An owner has a second way: `cf recover <space> <position>` takes the whole space back, and
closes the ratings again after they were read.

Confirmed by a second run. `open` takes `RequiresOwner` now, so a friend cannot send it
and then undo it. The event of `once` runs as the person who installed the page.

### After `cf undo`, a name can stay in a list that a later event has extended

Kind: surprise. Severity: small. Checked: run.

Ben rated, and then Cleo. Each event pushes a row and stores a list of who has rated:

```text
s.sealed.push({ flat, by: issuer, stars });
flat.rated = [...flat.rated, issuer];
```

When Ben undid that event, the row was gone, and `rated` still held Ben and Cleo. So the
public list said that all had rated, and a rating was missing. A handler cannot assume
that two values written by one event are both there later. `open()` in `hunt.ts` takes the
name out again. When Ben changed a rating and undid the change, nothing was wrong.

Confirmed by a second run.

### The key of a `once` call is used up, also if the handler did nothing

Kind: documentation. Severity: small. Checked: run.

The key is a counter in the state. After `cf recover` to an earlier position, the counter
reached a value that it had had before, and the event was not sent, although everything
was rated again. Another press raised the counter, by design. The guide says that a call
sends once for each new key, and does not say that a restored space keeps the old ones.

Confirmed by a second run. After a recovery the page showed that all had rated, and
nothing opened. The key is a random number now, and the next rating opened the flat in
each of three recoveries.

### A part for each row raises the number of rows that a page holds

Kind: surprise. Severity: small, and useful. Checked: run.

With the card of a flat written inside the `map` of the page, `cf test` refused the page
with 100 flats and eight friends (`projection refused: Limit`), and opened it with 90.
With the same card as a part, `<House flat={flat} … />`, it opened with 400. On the server
200 were tried and opened. I did not look for the cause in the code. The price: `cf test`
does not draw a part, so its buttons are not in any test.

Corrected by a second run: that was with closed ratings. With eight ratings open on each
flat, `cf test` opens 110 flats and refuses 150. The server opened 150 of them, for a
writer and for a reader.

### A part that takes a row with a `PerUser` field cannot be tested alone

Kind: missing feature. Severity: small. Checked: run.

`House({ flat: { address: "…", mine: 0, … }, … })` in a test gives
`unsupported nested scope on mine`, at the line of the part and not of the test. The input
is `flat: Flat`, and `Flat` has `mine: PerUser<Default<number, 0>>`. A page that holds a list
of `Flat` takes the same literal.

### A list that is sorted by what a press changes moves under the pointer

Kind: documentation. Severity: small. Checked: run for the move, read only for the rest.

The first version put the flats first that waited for the viewer. A rating moved its card
away, and the next flat took its place, where a second click would have rated it. The
order now depends only on what nobody presses twice.
