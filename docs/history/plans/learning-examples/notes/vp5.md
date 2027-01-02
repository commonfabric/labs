---
status: historical
created: 2027-01-02
archived: 2027-01-02
reason: "Notes that an author or a tester took while the learning examples were built."
---

# Notes from verifying the practice patterns pixel-canvas and quiz-night

### A field that the handler clears keeps its old text

Kind: surprise. Severity: costs time, wrong data. Checked: run in a browser with real
key events, on a busy Mac (load about 35).

```text
const add = handler<{ text: string }, State>(({ text }, s) => {
  s.lines.push({ text });   // shared
  s.draft = "";             // PerSession
});
<cf-input value={s.draft} oncf-input={write} oncf-submit={() => add({ text: s.draft })} />
```

Expected: after Enter the field is empty, and the next word begins there. What happened,
with words typed one after the other and the same time between all keys:

```text
60 ms     alpha, alphabravo, alphabravocharlie, … , hotel, india
120 ms    alpha, bravo, … , hotel, hotelindia
200 ms    nine words, as typed
```

If the person types before the `""` of the handler arrives, the field keeps the old
text, and the next row gets both words. No letter was lost. A native `<input>` in a
`<form onSubmit>` does the same.

`cf-message-input`, which keeps its own text and sends it with `oncf-send`, had no
such case in 27 words. So use it for a field whose text is stored and then emptied.

The same with a number, where a button stores `s.marks` and sets it to 0: if somebody
presses again within 50 ms, the same marks are stored twice (26 and 110 in place of
20). With a second handler that only clears the tab value, called from `onClick`
while `onPointerUp` stores, the sum was right each time.

Examples in which one handler stored shared data and emptied typed text when this was
run. Since then 13 uses `cf-message-input`, and `garden-year` empties its form in a
second handler. Finding 1 of `../FINDINGS.md` says what changed in the others.

- One field and Enter, where it happens in practice: 13 (`putInOther`) and
  `garden-year` (`add`). Both stored "alphabravo" with 60 and 120 ms between keys.
  With 200 ms, 13 joined all six words and `garden-year` two
  pairs. With
  a pause of about a second between the words, 13 still joined one pair in four.
- Several fields, or a button, where the next text begins later. I did not run these:
  04 (`hangUp`), 11, 12, 15, 16, 20, 23, 28, 30 (`shelf`), 37, 38, 39 (`tell`),
  `car-care` (`read`), `lent-things`, `moon-calendar`, `phrase-book`, `quote-jar`,
  `reading-digest`, `savings-goal`, `quiz-night`.

### A button that is let go outside the page is never reported

Kind: missing feature. Severity: costs time. Checked: run with real mouse events.

`pixel-canvas` stored a line on `onPointerUp` of the frame around the paper. A line
that ran further out looked painted to the person who drew it, was never stored, and
went on following the mouse without a pressed button. An event has no `buttons`, and
there is no `onPointerLeave`, `onPointerCancel` or pointer capture, so a handler cannot
find out. Done instead: while a line is open, an element in the frame ends it on the
first `onPointerMove`. With two people on a busy machine, 47 of 48 quick strokes past
the edge were stored. A stroke that reaches the edge within about 40 ms can still
be lost.

A finger that scrolls the page begins a line too. Two squares stayed on the screen of
that person until their next press, and nobody else had them. The line is pale now
until it is stored.

An event calls exactly one handler ("call a bound handler in the event"), so storing
and clearing took two nested elements.

### The last player can answer again after seeing the answers

Kind: documentation. Severity: blocks a promise. Checked: run.

`vp8.md` has what `cf undo` takes back. In `quiz-night` the last answer also opens the
answers. Cleo answered last, saw the right number, and undid the event:

```text
cf undo <space> <event of the answer>     committed, and the answers were closed again
cf call <quiz>/answer {"text":"8849",…}   committed, and Cleo got the point
```

The pattern cannot prevent it. Its comment names it now.

### Equal distances are not equal

Kind: documentation. Severity: small. Checked: run.

`Math.abs(0.1 - 0.2) === Math.abs(0.3 - 0.2)` is false, as in every JavaScript
program. In `quiz-night` only one of two equally close players got the point. All
tests had whole numbers. An example that compares differences should round them.

### After three quick presses, a message that names no cause

Kind: surprise. Severity: small. Checked: run once.

Three real presses within 120 ms on "Ask it" stored one question, as they should. The
page then said "What this action needs does not exist, or you cannot open it." A
single late press of another player gave the message of the handler, "Somebody is
still thinking."
