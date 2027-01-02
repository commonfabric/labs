---
status: historical
created: 2027-01-02
archived: 2027-01-02
reason: "Notes that an author or a tester took while the learning examples were built."
---

# Notes from building the practice patterns pixel-canvas and quiz-night

### A handler that stores shared data and clears a tab field loses what came since

Kind: surprise, documentation. Severity: blocks. Checked: run.

A second run did not see the loss. The final pattern with one handler, which
stores the picture and clears the line, kept all of 112 strokes, by one person and
by two at once, with 0, 60 and 120 ms between them. What it saw is that the clearing
comes late or not at all: see "A field that the handler clears keeps its old
text" in `vp5.md`. The builder's first version was not kept.

```text
const paint = handler<…, State>((_, s) => {
  sheet.pixels = painted(sheet.pixels, s.line, …);   // shared
  s.line = [];                                       // PerSession
});
```

Expected: the line of this stroke is emptied. What happened: the handler runs on
the server, and by the time that its `[]` arrives the person has begun the next
stroke, which is then emptied too. With 120 ms between strokes, 2 of 8 were lost,
without any message. Done instead: `paint` leaves the line alone, and a second
handler, which touches only the tab field, empties it in the browser. With that, no
square was lost by two people who painted at once, with pauses of 0, 40, 80 and
120 ms between strokes. The guide could say that one handler should not write both.

A `Presence` field that was written in the same pointer handlers, to show the others
where somebody paints, also made strokes disappear, in both of two runs. I left it
out and did not look for the cause.

### A page cannot be painted on with a finger

Kind: missing feature. Severity: costs time. Checked: run.

Confirmed by a second run, except for what a stroke outside the frame does now.
The styles refuse `touch-action`, and there is no `onPointerCancel`,
`onPointerLeave` or pointer capture. So a finger that moves over the picture scrolls
the page. The pattern tells people to drag with a mouse and to tap with a finger.
A stroke that ends outside the element is caught with `onPointerUp` on a frame
around it. Since `vp5.md`, the frame ends the line as soon as the pointer reaches it.

### What a stroke costs, as one text and as one row for each stroke

Kind: documentation. Severity: costs time. Checked: run, on a busy Mac (load 45 to 70).

The time until the other page shows a stroke (median of 8; 2 for the last value),
and the processor time of the server for each stroke:

```text
strokes before    one text of 256 letters    one row for each stroke
0                 187 ms, 193 ms              52 ms,   44 ms
100               325 ms, 273 ms             239 ms,  349 ms
300               131 ms, 194 ms             211 ms, 1050 ms
```

With rows, each stroke made the server draw all strokes again, and after the last
measurement the page said "The server could not load this view, because it reached
the limit “fuel” (16777216)." With the text, the cost did not grow. The differences
inside the first column are those of the load on the machine.

At about 30 strokes in a second, which no person reaches, both forms stopped the page
with "Row client delivery backlog exceeded". It did not recover, and it still showed
"1730 changes are not saved yet".

### A very small number inside `calc()` closes the whole page

Kind: bug. Severity: blocks. Checked: run.

```text
<div style={`left:${s.at}%`} />                   opens for at = 0.000000016
<div style={`left:calc(${s.at}% + 0.4375rem)`} /> is refused for that value
```

Confirmed by a second run. `cf test` does name the style, if the value is set by a
test: ``a style holds a refused declaration: `left:calc(1e-8% + 1rem)` ``.

JavaScript writes the number as `1.6e-8`, which CSS allows in both places. `cf read
…/%5BUI%5D` gives `{"class":"not-found","status":"refused"}`, and the browser says
"This page does not exist, or you cannot open it." One player who answered
999999999999.25 so closed the quiz for everybody. The message does not name a style,
and I first looked for a private name. Done instead: round the number.

### A list with more than about 4,000 rows closes its page, also if the view takes a slice

Kind: surprise. Severity: blocks. Checked: run with `cf test`.

`answers` in quiz-night is a list that only the people in a role can read. With
3,600 rows the page opened, and with 4,200 each view was refused with `query refused:
Limit`. Reading only `s.answers.slice(-2000)`, in the view and in the output, did
not help.

Corrected by a second run: the page is refused only for somebody who can read the
list. With an empty role, pages with 4,200 and 8,000 rows opened. A list without a
label opened with 8,000 rows and `slice(-10)`. With the label, `slice(-10)` opened
with 4,000 rows and was refused with 4,200. So a slice seems to be taken after the
whole labeled list has been read into an array, which holds at most 4,096 elements
("An array holds at most 4,096 elements" in `compiled.md`). The guide does not say
that a label has this effect on a slice.

The handler that closes a round could not remove old rows either
(`for (const old of s.answers.slice(0, -1000)) s.answers.remove(old)`): `refused
policy`. Done instead: a public number counts the answers, and at 3,500 the page says
that the quiz is full and stays open.

Corrected by a later run in `cf test`. The label matters, and so does what the view does
with the list. With 4,500 rows, a view was refused if it passed `slice(-2000)` of a
list with `UserRole` readers to a function. With 3,600 it opened. The same view of a
list without a label opened with 4,500 rows, and so did `slice(-50).map(…)` of a
labeled list with 4,400. A page that does not use the labeled list opened with 4,500
too. An array holds at most 4,096 elements, which fits these numbers.

### How far the two pages grow

Kind: documentation. Severity: blocks. Checked: run with `cf test`.

```text
                                          first version       now
quiz-night, six players                   60 rounds open,     590 rounds open,
                                          120 refused         then "full"
quiz-night, 20 rounds                     12 players open,    60 players open
                                          24 refused at 10
pixel-canvas, pictures on the wall        refused with 5      100 open, then "used"
```

What helped: one pass through the answers for the whole page, in place of one for
each player and each question. One pass through a picture for all eight colors. Four
pictures at once on the wall. All tests had passed before this. A server gives a view 16
times the fuel of `cf test` (`size-21-40.md`), so its limits are higher.

### A role-only list: what an owner sees, and what not

Kind: documentation. Severity: small. Checked: run.

`answers: Confidential<…, readonly [UserRole<"readers">]>` with an empty `readers`
list was refused to the owner, to a writer and to the author of a row. This held for
`cf read`, for a branch, for `cf history` (which shows no values), and for the data
that the browsers received. To check the last one I recorded the frames of the
WebSocket with the DevTools protocol, expanded them (each is a zlib stream), and
searched them for the number. The same search found the number once the round was open.
A search without expanding them finds nothing at any time, and so proves nothing.

An owner can add themself with `cf bind`, as the notes on 24 say. The page shows a
warning for as long as the list is not empty during a question.

An event field with the label `AnyOf<[Me, UserRole<"readers">]>` cannot be stored in
this list: `policy`. The field of the event has to be without a label.

### Smaller ones

Kind: documentation. Severity: small. Checked: run.

- A predicate in a test cannot take a letter of a text (`(p) => p[0] === "r"`):
  "unsupported or ill-typed pure test expression". The pattern exports the picture as
  a list of lines.
- `control("region", "Points")` does not find `<section aria-label="Points">` in
  `cf test`. The browser reports a region.
- A list of principals takes `s.given = []` and no `push`, and a list of rows takes
  `push` and no `= []`. The message for the second is about "a mutable array of Row"
  and does not name another way to empty the list.
- `list.slice(from, from + 4)` in a view gives "Use at most one scalar input per list
  slice bound". `list.slice(from).slice(0, 4)` works if `from` is a field.
