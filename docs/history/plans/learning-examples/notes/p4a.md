---
status: historical
created: 2027-01-01
archived: 2027-01-02
reason: "Notes that an author or a tester took while the learning examples were built."
---

# Notes from the practice patterns chord-sheet and phrase-book

### A long text that a handler accepts can refuse the page to everybody

Kind: surprise. Severity: costs time. Checked: run with `cf test`, not in a
browser.

`chord-sheet` computes its page from one stored text. The handler that saves the
text does little work, and the view does much, so the save was accepted and the
next step said `projection refused: Limit`. The editor that could shorten the
text is in the same view, so nobody can reach it. The first version stopped at
20 lines with 80 chords, which is an ordinary song.

What helped, for a text with about 24 different chords:

- Reading each different chord once and keeping the result in a `Map`, in place of
  a regular expression for each of 480 chords. From fewer than 20 lines to 120.
- Checking the first letter with `includes` before the regular expression.
- Collecting the pieces of a long line in an array and joining them, in place of
  `+=`. A single line of chords went from 500 characters to 1,500.

The pattern now refuses a text of more than 2,500 characters or 200 chords. I
found these numbers by trying texts of several shapes in `cf test`. A server gives a
view 16 times as much fuel (`size-21-40.md`), so the pattern refuses earlier than it
has to. The guide could say that
whatever a handler accepts must also fit the work of the view, and a way to ask
for the cost of a view would replace the trial.

### `Math.PI` is refused

Kind: missing feature. Severity: small. Checked: run.

```text
const angle = place * Math.PI / 6;
```

```text
styles.ts:17:25 unsupported member PI for Binding
```

`Math.sin` needs it in nearly every use. "Binding" does not tell the author that
`Math` has functions only. To place twelve buttons on a circle, `chord-sheet`
uses `transform:rotate(90deg) translateY(-7.25rem) rotate(-90deg)`, which is
shorter anyway.

Confirmed by a second run.

### A loop cannot go through a `Set`

Kind: documentation. Severity: small. Checked: run.

`for (const chord of chords)`, where `chords` is a `Set<string>`, gives
`expected an array`. `for (const chord of [...chords])` works. The editor accepts
both, and the message does not say what to write.

Confirmed by a second run.
