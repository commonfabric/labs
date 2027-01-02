---
status: historical
created: 2027-01-02
archived: 2027-01-02
reason: "Findings about the language and the runtime at commit 831a237e45, from building the learning examples."
---

# What the learning examples show about the language and the runtime

This report sums up the notes in [`notes/`](notes/). They were written while
forty numbered examples and 39 practice patterns were built, checked and used in
a browser, and while 25 readers who did not know the language each wrote one
pattern. It is for the person who decides what to repair first.

## In two minutes

These five repairs would help authors most:

1. Send what was typed with a press, and empty a form at once ([1][f1]).
2. Withhold only the value that is private, and not the whole page ([2][f2]).
3. Let a list inside a list compare with the row around it ([3][f3]).
4. Ignore the second press of a double click on another control ([4][f4]).
5. Let `cf test` allow the server's work and draw all parts ([10][f10]).

What works well: several people on one page, parts inside parts, and two
protections. A reviewed press stored nothing when a price or a text changed
during the press, and `cf save` refuses a version that shows a stored private
list to more people.

## Summary

Most of what was planned can be built. Four things stand in the way of authors
and of the people who use a pattern.

- **What a person types or presses quickly is stored wrongly.** A form can join
  two entries, or lose the last letter or a whole entry, and nothing reports it.
  21 of the first 68 patterns were changed, and a form with several fields still
  fails on a slow page (finding 1). The second press of a double click often reaches
  another button, for example "Remove" of the next row. 45 patterns were changed
  because of it (finding 4). A date field stored a wrong day in up to 8 of 30
  tries (finding 15), and a text that was typed for one row was saved with
  another in seven patterns (finding 21). A draft declared as `compiled.md`
  recommends, `PerSession<Confidential<…>>`, is often refused when the person
  saves it ([choir](notes/choir.md)).
- **The compiler refuses common forms, and its message does not name the
  cause.** A list inside a list, a list that the page computes, and starting
  rows beside `once` are the main ones (findings 3, 5, 9 and 11). The compiler
  stops at the first error, so each one costs a run. New readers without
  the examples had 9 to 21 runs that did not compile for one pattern, and nine of
  the first ten named the list inside a list.
- **A page closes as a whole.** One value that a page may not show removes the
  whole page, and so does too much work for its rows. Nobody can then repair it
  from the page. 12 patterns had trouble with a value that only some people may
  read (findings 2 and 7). In 10 examples a server refused the page, or a part
  of it, after enough rows had been added (finding 6). For a withheld value the
  person reads "This page does not exist, or you cannot open it.", which is not
  true (finding 8).
- **`cf test` answers wrongly in both directions.** It does not draw the parts
  of a page, waits for each answer, and presses buttons that are disabled, so
  quick presses, button names, forms, date fields and live values fail only in a
  browser (findings 1, 4, 13, 14, 15 and 17). It also refuses pages that a
  server opens, because it allows a sixteenth of the server's work. 11 patterns
  were changed after a refusal that nobody had seen on a server (finding 10).

Five more repairs are confined to one known place in the source: the work that
`cf test` allows (10), the name of `cf-button` (13), `cf-button` in a form (14),
starting rows beside `once` (9), and the white background of `cf-code-editor` in
dark mode ([b16-18](notes/b16-18.md)).

The section [Security and privacy](#security-and-privacy) is separate. Its first
five entries let somebody read a value that a pattern promises to withhold, or
take back something that it calls final.

### How to read this report

A number such as 21 is an example in `patterns/examples/learn/`, and a name such
as `quiz-night` a directory in `patterns/examples/learn/practice/`. Paths start
at `runtime/` if nothing else is said. "Run" means that somebody saw it happen,
and "read" that somebody found it in the source.

Two builds of the program were used:

- "Repeated" means that the smallest source was run again for this report with
  `cf test`, built from commit 831a237e45, which contains `main` of January 2.
  The cited lines of the source are those of the same commit.
- What is said to have been seen on a server or in a browser was run with the
  build of commit 4aeaca3d49, before that merge, and not again. The first change
  of a `Text` is the exception: it was run with both.

The merge contains #11238 and #11353. Each repairs a fault that is not listed
here: a personal field without a default in a row of a list, and an instance
without a view that a page passes to a part. No finding below changed with them.
Pull requests are those of `commonfabric/labs` on January 2, 2027.

#11664 was merged after the findings were written, and the report keeps the old
names. The refusal `policy` is now `label` if the limits of a value decided, and
`evidence` if a reviewed press or a declared source is missing. In `cf test`,
`projection refused: Refused` and `query refused: Refused` are now
`… refused: label`, and `display refused: Refused` is
`display refused: unavailable`. In place of "This action is not allowed by the
space's policy." a person reads "The label on this data does not allow this
action." or, for `evidence`, "The page changed before this action arrived. Check
the page and try again."

#11664 does not repair finding 8. With a build of `main` that contains it, a page
with one private value still says "This page does not exist, or you cannot open
it." The other two sentences also came again, for a live value (17), for a part
that calls an instance (18), and for the draft of `choir`. What is clearer is a
failed computation in a handler, such as `BigInt("12a")`: it says "The pattern
could not finish this action." in place of "The action failed on the server." By
its description, the text that an instance in another space throws can now reach
the person, which was not tried. The smallest sources of
[REFUSALS.md](../../../../patterns/examples/learn/REFUSALS.md) gave the same
results as before, apart from the new names.

## The findings that matter most

| | Finding | Examples | Seen in | Confirmed | Open pull request |
| --: | --- | --- | --- | --- | --- |
| 1 | [A form stores joined or cut-off text after quick typing](#1-a-form-stores-joined-or-cut-off-text-after-quick-typing) | 7 seen, 21 changed | browser | yes | 11831 for lost letters |
| 2 | [After a page reads a private value, its public values count as private](#2-after-a-page-reads-a-private-value-its-public-values-count-as-private) | 12 | server, browser, test | yes, repeated | 11165 in part, 11521 (draft) |
| 3 | [A list inside a list cannot use the row around it](#3-a-list-inside-a-list-cannot-use-the-row-around-it) | 6 | test | yes, repeated | none found |
| 4 | [The second press of a double click reaches another control](#4-the-second-press-of-a-double-click-reaches-another-control) | 45 changed | browser | yes | none found |
| 5 | [Only stored rows can become elements](#5-only-stored-rows-can-become-elements) | 10 | test | yes, repeated | none found |
| 6 | [A page whose rows need too much work closes for everybody](#6-a-page-whose-rows-need-too-much-work-closes-for-everybody) | 10 | server, browser | yes | none found |
| 7 | [A value for a role closes the page to everybody else](#7-a-value-for-a-role-closes-the-page-to-everybody-else) | 2 | server, test | yes, repeated | 11165 for a field |
| 8 | [One sentence stands for many causes, and nothing is logged](#8-one-sentence-stands-for-many-causes-and-nothing-is-logged) | 11, and 4 more for a press | server, browser | yes | 11165 in part |
| 9 | [Starting rows exclude `once` and `agent`](#9-starting-rows-exclude-once-and-agent) | 4 | test | yes, repeated | none found |
| 10 | [`cf test` passes what fails in a browser, and refuses what a server opens](#10-cf-test-passes-what-fails-in-a-browser-and-refuses-what-a-server-opens) | 12 and 11 | test, browser | yes, repeated in part | none found |
| 11 | [`interface` means a stored row, and the message does not say so](#11-interface-means-a-stored-row-and-the-message-does-not-say-so) | 10 | test | yes, repeated | none found |
| 12 | [Starting rows hold few types, and their file cannot be imported](#12-starting-rows-hold-few-types-and-their-file-cannot-be-imported) | 16 | test | yes, repeated | none found |
| 13 | [`cf-button` has a wrong name or none for a screen reader](#13-cf-button-has-a-wrong-name-or-none-for-a-screen-reader) | 12 | browser | yes | none found |
| 14 | [`cf-button` and `cf-input` do not take part in a form](#14-cf-button-and-cf-input-do-not-take-part-in-a-form) | 5 | browser, test | yes | none found |
| 15 | [A date field loses what a person types](#15-a-date-field-loses-what-a-person-types) | 11 | browser | yes | none found |
| 16 | [No page can learn the day where its reader is](#16-no-page-can-learn-the-day-where-its-reader-is) | 7 | browser, test | yes | none found |
| 17 | [Live values are lost in four ways](#17-live-values-are-lost-in-four-ways) | 2 | browser | yes | none found |
| 18 | [Parts that work in a test are missing or do nothing in a browser](#18-parts-that-work-in-a-test-are-missing-or-do-nothing-in-a-browser) | 3 | browser | yes, two cases no | 11594 (draft), 11817 |
| 19 | [The editor offers attributes that the compiler refuses](#19-the-editor-offers-attributes-that-the-compiler-refuses) | 15 | test | yes, repeated | none found |
| 20 | [Two people or two quick presses undo each other or count twice](#20-two-people-or-two-quick-presses-undo-each-other-or-count-twice) | 31 | browser | 6 of 31 | none found |
| 21 | [A text that is typed for one row is saved with another](#21-a-text-that-is-typed-for-one-row-is-saved-with-another) | 10 | browser | yes | none found |

"Test" means `cf test`, which also shows what the compiler refuses. "Server"
means a local deployment, used by `cf` or by a browser.

### 1. A form stores joined or cut-off text after quick typing

**What happens.** Somebody types a text, presses Enter, and types the next one.
Three things can go wrong, and nothing reports them:

- *Joined entries.* If one handler stores the text and empties the field, the
  field keeps its old text until the answer of the server arrives. What is typed
  before that is added to it. After "alpha", Enter and "bravo", the list holds
  "alpha" and "alphabravo".
- *Lost letters.* If the press sends the text of the page, as in `onClick={() =>
  add(s)({ text: s.draft })}`, and comes right after the last key, the last
  letter is missing. In `flat-hunt`, "0 Oak Lane x0" was stored as "0 Oak Lane
  x".
- *Lost entries.* If the page has no text yet at that moment, the handler that
  stores refuses the empty text, and the one that empties the form takes the
  whole entry away.

This is the usual form, with one handler:

```text
const add = handler<{ text: string }, State>(({ text }, s) => {
  s.lines.push({ text });   // shared
  s.draft = "";             // PerSession
});
<cf-input value={s.draft} oncf-input={write} oncf-submit={() => add({ text: s.draft })} />
```

**Measured** ([f1](notes/f1.md)). The numbers are entries stored whole, of 20,
typed with real keys, 30 ms apart. The four numbers in a cell are for 0, 10, 30
and 60 ms between the last key and Enter. On the fast page, the next entry of
`lent-things` began 60 ms after Enter. On the slow page, which Chrome slowed six
times, it began after one second. In 04 it began once the sign had changed. A
press with the mouse gave similar numbers.

| Form | Enter | Enter, slow page |
| --- | --- | --- |
| `lent-things` (two fields), one handler stores and empties | 1, 1, 4, 1 | 2, 1, 1, 1 |
| `lent-things`, the page sends the values, and a second handler empties | 2, 16, 20, 20 | 0, 0, 0, 1 |
| `lent-things`, the handler reads the stored fields, and a second one empties | 20, 20, 20, 20 | 20, 20, 20, 18 |
| 04 (one field), one handler | 9, 20, 20, 20 | 0, 0, 2, 17 |
| 04, the page sends the text, and a second handler empties | 3, 20, 19, 20 | 0, 0, 7, 18 |
| 04, the handler reads the stored field, and a second one empties | 20, 20, 20, 20 | 20, 20, 20, 20 |
| `cf-message-input`, in a copy of 06 | 20, 20, 20, 20 | 20, 20, 20, 20 |

The first row has joined entries. In the second row, the missing entries lack
their last letter on the fast page, and on the slow one nearly all were lost. In
the rows of 04, most of the missing ones lack their last letters.

**Who is affected.** Everybody who types into a form, and more so on a slow
computer. It was seen in 04, 11, 13, `flat-hunt`, `garden-year`, `lent-things`
and `reading-digest`. In 13 one pair of words in four was joined even after a
pause of about a second. 21 patterns were changed because of it:

- 04, 11, 23, 37, 38, 39, `garden-year`, `lent-things`, `moon-calendar`,
  `phrase-book`, `quote-jar`, `reading-digest` and `savings-goal` have a second
  handler that empties the form, and the first one reads the stored fields.
- 12, 16, 29, `chord-sheet`, `flat-hunt` and `quiz-night` read the stored
  fields. They take one entry at a time.
- 13 and 30 use `cf-message-input`.

15, 20 and `car-care` still empty the fields in the handler that stores. The
server and the browser ran on one busy computer, so the times on another one
will differ.

**Cause.**

1. The server runs a handler that stores shared data, unless the browser can
   predict it. The browser then writes the values of the tab only after the
   event is confirmed (read for this report, not traced: `committed_session`,
   `core/exec/src/client/mod.rs:3883-3885`). A handler that changes only the tab
   runs in the browser at once, but not if it reads `time` or `utcDay` from its
   third parameter (read, `core/compiler/src/lower/view.rs:422`).
2. A field shows a letter at once, and the rest of the page gets it only after
   the handler of the field has run. A press sends the values that the page
   showed (read: CLIENT-141, and the description of #11831).
3. The guide recommends the faulty form twice: "Submit a guarded draft" says
   "save the notice and clear the draft in the same handler", and "Two presses
   before the first answer" says "empty the field in the handler that saves its
   value". It does not say which handlers run in the browser.

**What the examples do.** The handler that stores takes no text from the page
and reads the stored `PerSession` fields. A second handler, on `onSubmit`,
changes only the tab, so the browser runs it at once:

```text
const lend = handler<void, State>((_, s) => {
  const what = s.what.trim(), to = s.to.trim();
  if (what === "" || to === "") throw new Error("Fill in both fields.");
  s.loans.push({ what, to });
});
const clearForm = handler<void, State>((_, s) => {
  if (s.what.trim() === "" || s.to.trim() === "") return;  // `lend` refuses it
  s.what = "";
  s.to = "";
});
<form role="form" onSubmit={clearForm(s)}>
  …
  <button type="submit" onClick={lend(s)}>Make a card</button>
</form>
```

The form has four traps of its own. The second handler has to keep what the
first one refuses. In `interview-practice` it emptied the field after a refusal
by the server, so that pattern keeps one handler. The button must always be
there: 04 showed it only while there was text, and Enter without a button only
emptied the field. And the second handler must not read `utcDay` itself, so 11
and `savings-goal` send it the day.

**What remains.**

- No form for several fields that was tried is safe on a slow page. With the
  last form of `lent-things`, a page slowed six times and the next entry 500 ms
  after Enter, 1 of 20 entries was stored whole. With 200 ms the page said "Row
  client delivery backlog exceeded".
- `cf-message-input` empties itself and stored 20 of 20 there even with 60 ms.
  It holds one text only.
- A `Confidential` draft cannot use the form above. In `message-in-a-bottle` the
  server refused every press whose handler read the draft ("This action is not
  allowed by the space's policy."), while the tests passed. This pattern still
  sends the text of the page, so a quick press can lose its last letter. It
  works because the argument of a press carries no label, which is entry 1 of
  [Security and privacy](#security-and-privacy). A repair of that entry has to
  give such a draft another way.

**Confirmed** in a browser on a server with real keys, in seven patterns and a
small source. `cf test` cannot show it: for this report a source with one
handler stored "alpha" and "bravo" there.

**Repair.** #11831 adds to a press what the person had typed before it. By its
description it ends the lost letters. It does not mention joined entries, and it
was not tried. For those, empty the field in the browser at once, also if the
server has to run the handler, or keep the letters that were typed after the
press. A component that holds several fields as `cf-message-input` holds one
would also help. Change both sections of the guide. #11786, #11802 and #11825
let the browser run more handlers, which can make joined entries rarer. None of
them names the case.

Notes: [f1](notes/f1.md), [vp5](notes/vp5.md), [f3](notes/f3.md),
[f5](notes/f5.md), [vp10](notes/vp10.md), [p5b](notes/p5b.md).

### 2. After a page reads a private value, its public values count as private

**What happens.** A profile is private until its owner publishes it. If a page
shows the name from such a profile, its owner can often not open the page,
though this person may read everything on it. On other pages a press is refused
with "This action is not allowed by the space's policy." Everybody else sees no
fault.

**Who is affected.** Everybody with a private profile, which is the normal
state, and everybody who makes a profile private later. The page closed in 21,
22, 37, 38, 39, 40, `tool-library` and `house-rules`. A component with a value
from another space closed it in 28 and 30. A press was refused in 24, 38, 40 and
`message-in-a-bottle`. These are 12 patterns.

**Cause** (read, and it fits every variant that was run):

1. A page is one function. After it has tested the private value in a condition,
   each later value that it computes gets the limits of the private one.
2. A property of a `cf-` component takes public values only. `sink_at` in
   `core/exec/src/cfc/sinks.rs:197` sets that limit. `aria-label` and
   `aria-pressed` are not among the exceptions in `DRAWN`,
   `core/verify/src/plan/viewer.rs`.
3. `Frame::project` refuses the whole page for such a value,
   `core/exec/src/subs/mod.rs:623-627`. `selected_by` in
   `core/exec/src/render/targets.rs:138-143` prevents the milder result, in
   which only the property stays empty.

The compiler computes values first if they are public by their declaration.
`declared_public` in `core/compiler/src/lower/view/first.rs:20-35` leaves out
optional references to rows, `myRole()` and values from another instance. These
are the three kinds that closed the pages. For a press, the compiler turns the
number `3` into a column of the page, and a tab field then refuses its limits
(`core/compiler/src/lower/view.rs:823`,
`core/exec/src/runtime/machine/state.rs:1384`).

CLIENT-62 in the specification does not ask for the refusal. It says that such a
value leaves only its property empty.

**Smallest source.** It needs no second space, so `cf test` shows it:

```text
type Mine = readonly [{
  type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal;
}];
interface State { note: PerUser<Confidential<Default<string, "">, Mine>> }
export default pattern((s: PatternState<State>) => {
  const name = s.note === "" ? "" : s.note;
  return { [UI]: (
    <div>
      <p>{name}</p>
      <cf-input aria-label={myRole() === "owner" ? "a" : "b"} />
    </div>
  ) };
});
```

`cf test` says `display refused: Refused`. With `<input>` in place of
`<cf-input>`, or with the label computed in a `const` above `name`, the page
opens. The refused press did not appear in `cf test`, only on a server.

**What the examples do.** Only the part `learn/join.tsx` reads the profile.
Labels are computed before names. Buttons beside names are native ones.

**Confirmed** by a second run on a server, and repeated. One case in
[b40](notes/b40.md), a label `Shop for …`, could not be repeated.

**Repair.** Leave only the property empty, as CLIENT-62 says. Better, give each
value only the limits of what it depends on. #11165 removes the refusal of the
whole page and waits for a change of the specification. It does not change
handlers, so the refused press stays. #11521, a draft that waits for a decision,
would repair step 1 for views. #11824 has a similar title. It says that
everything computed under a condition on a private value is still refused, so it
does not help here.

Notes: [private-profiles](notes/private-profiles.md), [v21-22](notes/v21-22.md),
[v28-30](notes/v28-30.md), [b40](notes/b40.md), [p8](notes/p8.md),
[v23-25](notes/v23-25.md).

### 3. A list inside a list cannot use the row around it

**What happens.** Groups with their rows, such as comments below each post, do
not compile in the form that every author writes first:

```text
{s.lessons.map((lesson) => (
  <li>{s.notes.filter((n) => n.lesson === lesson).map((n) => <p>{n.body}</p>)}</li>
))}
```

```text
cannot capture `lesson` here because it is not a scalar literal. You can compute
it inside the callback, read it from state in a `map` or `filter`, or bind a
constant scalar. A comparator reads only its two arguments.
```

None of the proposals in the message helps. The same filter compiles if
`.length` or `.join(", ")` follows, so the message also points to the wrong
place.

**Who is affected.** 07, 14, 26, 38, `day-plan` and `moving-boxes`, and nine of
ten new readers. Two readers lost nine runs or more.

**Cause.** A limit of the compiler: an inner list of stored rows is a query of
its own, and it takes no value of the outer row. Nobody looked for the place.

**What the examples do.** A pattern for the row that gets the row and the whole
list, a choice among lists made above the outer one, or a fixed number of places
with `.at(n)`. [nest](notes/nest.md) has the results of 27 forms. A part inside
a part works for two levels ([vp9](notes/vp9.md)).

**Confirmed** by a second run, and repeated.

**Repair.** Accept the comparison with the outer row. Until then, say in the
message: "A list inside a list cannot use the row around it. Make a pattern for
the row, and pass it the row and the whole list."

### 4. The second press of a double click reaches another control

**What happens.** Somebody presses "Remove" twice, as many people do. The first
press removes the row. The page is drawn again, the next row comes up under the
pointer, and the second press removes that one too. The same happens where a
button makes place for its opposite, such as "Push the cork in" and then "Throw
the bottle".

With 300 ms between the presses, the second one approved another row in 37,
where it is a purchase, and in `house-rules`. Both have a reviewed button. Its
record is complete and true, so the server accepts it. In `message-in-a-bottle`
it threw the bottle. In 36 it could let a person read private notes again who
had just been shut out; this one was read in the source and not run.

**Who is affected.** Nearly every pattern with a button in a row. Of the 19
patterns in [f1](notes/f1.md), 11 did something that nobody wanted; the note
does not name them. The source of these 45 patterns was changed because of it,
by what their commits and comments say:

- 04, 06, 07, 10, 11, 13, 15, 18, 20, 21, 22, 23, 25, 26, 27, 28, 29, 30, 31,
  33, 35, 36, 37, 38, 39 and 40
- `bedtime-story`, `coffee-ratio`, `day-plan`, `family-tree`, `garden-year`,
  `house-rules`, `lent-things`, `medicines`, `message-in-a-bottle`,
  `moon-calendar`, `moving-boxes`, `potluck`, `project-rooms`, `quote-jar`,
  `reading-digest`, `row-counter`, `savings-goal`, `score-pad` and
  `seating-plan`

**Cause** (read for this report). A click is sent for the control that is under
the pointer at that moment. The listener of every event,
`client/src/render/renderer.ts:1355-1377`, does not look at how many clicks came
before it, although the browser counts them in `event.detail`. Reviewed controls
are protected only between the press and the release of one click
(`client/src/render/review-press.ts`). CLIENT-141 makes a second press wait only
if it uses a field of the tab that the first one can change. No part of the
client compares the control of a second click with that of the first.

**What the examples do.** One of four things: the row stays in its place with a
mark; the button exists only for the row that the person has chosen; removing
ends after one press; or opposite buttons have places of their own. In 11, 20,
22, 23, 28, `moving-boxes` and `potluck` the second press still takes the next
row, and a button brings it back.

**Confirmed.** Seen in a browser on a server with real mouse presses, 60 to 300
ms apart, in three notes. `cf test` cannot show it, because a test presses a
button by its name and not by its place: for this report a test removed a row
from a list of two, and the other row stayed. An earlier check with
`agent-browser dblclick` showed nothing, because that command sends one click
([vp35](notes/vp35.md)).

**Repair.** The question for the client is whether it should ignore the second
click of a double click (`event.detail` of 2 or more) when another control, or
the same control of another row, is under the pointer than at the first click.
Counters such as "+1" would go on working, because their control stays the same.
The notes propose this and nobody has tried it. Until then the guide needs a
rule, and "Review a saved copy" should say that an approved row stays in its
place.

Notes: [f1](notes/f1.md), [f3](notes/f3.md), [f4](notes/f4.md),
[flat](notes/flat.md).

### 5. Only stored rows can become elements

**What happens.** A page cannot make one element for each entry of a list that
it computes. Refused are the lines of a text, the result of a function, the list
in an answer of a model, and the words that a search found.

```text
{lines(s.text).map((line) => <li>{line}</li>)}         unsupported list source
{s.text.split("\n").map((line) => <li>{line}</li>)}    expected collection
{reading.lines.map((l) => <li>{l.item}</li>)}          expected a list pipeline
```

**Who is affected.** 05, 16, 17, 19, 23, 33, 35, 40 and `seating-plan`. A fixed
list from another file is refused too, as a constant and as the result of a
function (`medicines`). It decides the design: 19 stores its preview in rows,
and 33 shows a proposal as one text, so a person cannot leave out a line. In 40
it is why parts have up to 17 inputs.

**Cause.** Intended. LANG-53 gives each element the identity of its row, and a
computed value has none.

**What the examples do.** Store the entries as rows first, pass computed texts
as `string[]` to a part, map a written-out list of places (`[0, 1, 2].map((i) =>
…)`), or show one text.

**Confirmed** by a second run. The result of a function, the answer of a request
and the list from another file were repeated.

**Repair.** Accept a computed list whose elements are identified by their
position or by a stated key. Otherwise use one message for all sources that
names the three ways above, and state the rule where the guide introduces
`.map()`.

Notes: [b05-07](notes/b05-07.md), [b16-18](notes/b16-18.md),
[b19-20](notes/b19-20.md), [b31-33](notes/b31-33.md), [v34-35](notes/v34-35.md),
[v40](notes/v40.md), [p6](notes/p6.md), [vp9](notes/vp9.md).

### 6. A page whose rows need too much work closes for everybody

**What happens.** A server gives a page a fixed amount of work and of memory.
When the stored rows need more, nobody can open the page, not even to remove a
row. The press that added the last row was accepted, and nothing warns before.
The person reads:

```text
The server could not load this view, because it reached the limit “fuel” (16777216).
The server could not load this view, because it reached the limit “value-bytes” (33554432).
```

**Who is affected.** Everybody who uses such a pattern for a long time. These
ten examples reached a limit on a server, in a browser, in the form that they
had first. "Two years" is an estimate in the notes of what a diligent person or
group stores.

| Example | Rows | Two years | Opened with | Refused with | Limit | After a change |
| --- | --- | --: | --: | --: | --- | --- |
| 08 | books with long titles | 250 | 500 | 750 | fuel | unchanged |
| 11 | people | 150 | 265 | 280 | value-bytes | 400 open |
| 12 | nights | 730 | 900 | 1,000 | value-bytes | 3,000 open |
| 16 | recipes of 850 characters | 200 | 300 | 350 | fuel | 500 open |
| 16 | recipes of 4,100 characters | 200 | 80 | 90 | fuel | 350 open |
| 17 | entries of 340 characters, during a search | 730 | 730 | 850 | fuel | 2,000 open |
| 18 | cards that were answered | 2,000 | 350 | 400 | value-bytes | 4,000 open |
| 21 | turns | 3,000 | 3,000 | 4,500 | value-bytes | old turns are deleted |
| 23 | expenses of 12 people | 200 | about 100 | 200 | value-bytes | 284 open |
| 38 | entries of 9 people | 3,000 | 2,000 | 4,500 | fuel | 6,000 open |
| 40 | the part "Groceries" | 40 dinners, 40 items | not recorded | 40 more dinners and 180 more items | not recorded | 150 more dinners and 600 more items open |

In 12, 16, 17, 18, 21, 23 and 38 the refusal comes at or before one and a half
times the estimate. An earlier form of 23 was refused with 10 people and 20
expenses. In 17 the cause is the text of the search, which only the tab holds,
so opening the address again helps. In the others nobody can repair the page. A
version of `pixel-canvas` with one row for each stroke, which was only tried,
reached "fuel" after 300 strokes.

`cf test` refused more patterns, with much smaller numbers. That is part of
finding 10.

**Cause.** The server allows 16,777,216 units of fuel for a view (read,
`core/server/src/exec_core/window.rs`, lines 778-784). "value-bytes" is the
memory of one run. Dates and records in a list reach it before the fuel. Four
forms need the most, here with the limits in `cf test`:

| Form | Limit in `cf test` |
| --- | --- |
| Each row searches another list | 121 rows, and 1,250 with a `Map` filled once |
| Texts and dates computed in a list in the body, not in the row | 61 rows against 185 |
| A cut such as `slice(-50)` after the computed list, not before | 61 rows against 10,000 |
| A search through a whole text for each row, as `match`, `split` and `toLowerCase` do (16) | 21 recipes of 850 characters, and 5 of 4,100 |

The second form is the unexpected one: both sources do the same work for each
row. Nobody found which step repeats it.

**What the examples do.** They choose the rows first and compute only what the
page shows, show long lists in parts, and refuse more rows or longer texts in
the handler.

**Confirmed** in a browser on a server for every row of the table. For this
report the first two forms were repeated in `cf test`: with 200 rows the search
is refused, and a `Map` holds 1,000; with 80 rows the list in the body is
refused, and the same work in the row holds 160.

**Repair.** The notes propose a page that still opens with fewer rows, so that
somebody can remove some, and a message that names the expression and not only
the limit. The press that adds the row could also be refused. Until then the
guide needs the rule of [size-06-20](notes/size-06-20.md), "Let a page do its
work only for what it shows."

Notes: [size-06-20](notes/size-06-20.md), [size-21-40](notes/size-21-40.md),
[v23-25](notes/v23-25.md), [p5b](notes/p5b.md), [p3a](notes/p3a.md).

### 7. A value for a role closes the page to everybody else

**What happens.** A pattern stores a text or a list that only some people may
read, as in `Confidential<Default<Row[], []>, readonly [UserRole<"team">]>`, and
shows it. Nobody else can open the page, also while the list is empty. The guide
says: "The rest of the instance works as usual."

For a list, the condition `{s.team.includes(viewer) && …}` around it helps. For
a single field it does not help on a server, and `cf test` shows the page as if
it did. `isUnavailable(s.text)` about a field of the page itself closes the page
too.

**Who is affected.** 24, where the giver's page closed after an owner had taken
the envelope, and `message-in-a-bottle`. It was first seen while 36 was checked.
Every pattern with a secret for a group needs the way around it.

**Cause.** The display refuses the page for one value that it may not show, as
in step 3 of finding 2 (read).

**What the examples do.** The secret is in an instance of its own, and the page
shows it through `isUnavailable(s.bottle.text) ? … : …`.

**Confirmed** by a second run on a server for the field. Repeated in `cf test`
for the list and for the field without a condition.

**Repair.** #11165 shows "Not shown to you" in the place of a field. Its text
names a withheld list as a later change (1.6), for which no open pull request
was found.

Notes: [v36-37](notes/v36-37.md), [p8](notes/p8.md), [b23-25](notes/b23-25.md).

### 8. One sentence stands for many causes, and nothing is logged

**What happens.** "This page does not exist, or you cannot open it." appears for
a private value (2), too much work in one part (6), a value for a role (7), a
part that the browser cannot draw (18), a query of a closed instance, a number
such as `1.6e-8` in a style, and a part without a required input. `cf read`
answers `not-found` for the whole page in the same cases. The console is silent,
and in most of them the server's log is too. A whole page over its limit is the
exception: the page and the log name the limit.

Two more sentences do the same. "What this action needs does not exist, or you
cannot open it." appears for a live value (17) and for a row that somebody else
has just removed. It also appears after a press that did what the person wanted:
if the second press of a double click comes before the page has changed, it
names a row that is gone. Seen in 07, 14, 15 and `quote-jar` with 90 ms between
the presses, in 07 also with 300 ms, and in `quiz-night`. The handler does not
run for that event, so a pattern cannot prevent the message. "This action does
not accept what the page sent." appears for a `PatternRef` that is bound to a
value and for a part that calls an instance.

**Who is affected.** 21, 22, 24, 25, 28, 29, 30, 37, 38, 40, `reading-digest`,
`quiz-night` and `message-in-a-bottle`, of which 11 showed the first sentence
(all but 25 and 28), and 07, 14, 15 and `quote-jar` for the second one. People
cannot tell a fault from a missing right. Authors look for the cause by removing
parts of the page.

**Cause.** Not one place: each refusal is reduced to its class before it reaches
the page. Statement 11 of `docs/development/runtime-layers.md` says that "not
found" is not for something that the person may see.

**What the examples do.** Nothing helps in a pattern.

**Confirmed**, with the findings that are named here.

**Repair.** Tell the person who may open the instance that the page failed, and
why: a part over a limit, or a value that cannot be shown. Write the view, the
field and the rule to the server's log in every case. #11165 removes one of the
causes. Drop the second press of the same button for the same row, or show
nothing for it.

### 9. Starting rows exclude `once` and `agent`

**What happens.** A pattern that starts with example rows cannot use `once` or
`agent` anywhere, also if the call never reads the list:

```text
type State = { menu: Default<Cake[], [{ name: "pear" }]>; n: Default<number, 0> };
const tell = handler<void, State>((_, s) => { s.n = s.n + 1; });
export default pattern((s: PatternState<State>) => {
  const send = tell(s);
  return { send, n: s.n, call: once(send, undefined).pending };
});
```

```text
main.tsx:5:16 The compiler produced a plan that it cannot check for
`entry#default` (InvalidInputKind).
```

**Who is affected.** 31, 33, 34 and 35, which is every example with a rule or an
agent, or that needed one. 34 and 35 open without content. 31 cannot use one
request for the next, and 33 cannot store the lines of an answer.

**Cause** (read). `link_issues` in `core/compiler/src/lower/issue.rs:6-27` gives
every state field a stated scope as soon as the pattern has such a call.
`collection_defaults` in `core/verify/src/plan/schema.rs:976-1008` accepts
starting rows only for a field without one.

**What the examples do.** They start empty, or do without the call.

**Confirmed** by a second run, and repeated. With `Default<Cake[], []>` it
compiles.

**Repair.** Let the check accept the scope that the compiler itself has set.

Note: [b34-35](notes/b34-35.md).

### 10. `cf test` passes what fails in a browser, and refuses what a server opens

**What happens, first direction.** The findings above and below passed their
tests. What a test does not do:

| `cf test` | Consequence | Confirmed |
| --- | --- | --- |
| does not draw the parts of a page | no test of their controls, and none of finding 18 | second run |
| presses a control by its name and not by its place | none of finding 4 | repeated |
| has one space | a real private profile cannot be tested. `learn/testing/profile.tsx` stands in for one: after its `hide`, a page that closes for this reason fails with `display refused: Refused` (`house-rules`, `message-in-a-bottle`) | run |
| waits for each answer | finding 1 and the quick presses of findings 4 and 20 do not appear | repeated for findings 1 and 4 |
| presses a disabled button | a test proves what no page allows | repeated |
| submits a form that no browser would | finding 14 | repeated |
| refuses an event that creates two instances, or that stores a `PatternRef` | a server accepts both, so 24, 28 and 29 have no test for their main step | repeated |
| runs no handler that calls another instance | the same | run |
| has no drag and drop | 14 was refused in the browser | read |
| reports no limit at its last step | a page over the limit passes | run |

**Second direction.** `cf test` gives a view 1,048,576 units of fuel, a
sixteenth of the server's 16,777,216. It answers `projection refused: Limit` or
`query refused: Limit` for pages that a server opens, and names neither the
sixteenth nor the expression. Its limit times 16 is not the server's limit
either: 11 held 20 people in a test and 265 on a server, where the memory ended
first.

- Refused by `cf test`, and then opened on a server in the same form:
  `garden-year` (refused with 17 crops, opened with 200), 26 (2,477 waterings
  held, 5,500 opened), 20 (22 legs and 24), 08 with short titles (307 books and
  750), 09 (111 plants and 200), 10 (765 sets and 4,500) and 19 (1,421 payments
  and 3,600).
- Refused by `cf test`, and not tried on a server in that form: 33, `car-care`,
  `chord-sheet`, `savings-goal`, `moon-calendar`, `family-tree`, `medicines` and
  `house-rules`.

**Who is affected.** For the first direction, the authors of 04, 14, 15, 24, 25,
28, 29, 38, 40, `lent-things`, `quote-jar` and `reading-digest`, 12 in all. They
found a fault only in a browser, or had to check by hand. For the second, the 11
patterns whose page was computed in another way after such a refusal: 20, 26,
33, `garden-year` and the other seven names of the second list. `garden-year`
and 26 did not need it for the numbers that were tried, and for the other nine
nobody knows, because their first form was not tried on a server.

**Cause** (read). `core/workloads/src/pattern_test/mod.rs:39` has the fuel.
`core/workloads/src/pattern_test/execution.rs:1897-1903` admits one creation for
each event.

**What the examples do.** 23 and 38 test their number of rows with
`full.fixture.tsx`. For the real limit, an author has to fill a copy on a server
and open it in a browser.

**Confirmed** as the table says. The second direction was run in `cf test` and
in a browser with the same source, and the two constants were read.

**Repair.** Use the server's fuel in `cf test`, which is one constant. Print how
much of it the largest view used, and name the limit that was reached. Draw the
parts: they hide the most. Refuse a press on a disabled button. Accept several
creations.

Notes: [size-06-20](notes/size-06-20.md), [size-21-40](notes/size-21-40.md),
[vp34](notes/vp34.md), [b40](notes/b40.md), [p5a](notes/p5a.md),
[vp12](notes/vp12.md), [b28-30](notes/b28-30.md), [v23-25](notes/v23-25.md),
[b14-15](notes/b14-15.md), [b19-20](notes/b19-20.md), [q4](notes/q4.md).

### 11. `interface` means a stored row, and the message does not say so

**What happens.** The compiler treats an `interface` as the type of stored rows
and a `type` as a plain record. TypeScript does not, and the editor accepts
both.

```text
interface Row { n: number }
interface Plain { n: number }
interface State { one: Default<number, 0>; rows: Default<Row[], []> }
function sum(rows: readonly Plain[]): number { … }
const set = handler<void, State>((_, s) => { s.one = sum(s.rows); });
```

```text
Collection is not assignable to Array        sum(s.rows)
Array is not assignable to Array             sum(s.rows.slice())
Record is not assignable to Row              a record for an interface
```

**Who is affected.** 08, 12, 13, 19, 20, 23, 39, 40, `savings-goal` and
`project-rooms`. In 08, 20 and `project-rooms` the same message had a related
cause: a function without `PatternState`, an object without a type, and a record
with one more field.

**What the examples do.** `type` for records, events and the inputs of helpers,
and `interface` only for rows.

**Confirmed** by a second run. All three messages were repeated.

**Repair.** Name both types and the first field that differs, and say "declare
it with `type`". Or decide by use, and not by the keyword.

Notes: [b11-13](notes/b11-13.md), [b19-20](notes/b19-20.md),
[b23-25](notes/b23-25.md), [b38-39](notes/b38-39.md), [p3a](notes/p3a.md),
[v08-10](notes/v08-10.md), [vp67](notes/vp67.md).

### 12. Starting rows hold few types, and their file cannot be imported

**What happens.** Starting rows make a pattern show something before anybody
types. They are refused if the row type has, even in an optional field that no
starting row sets, a `Principal`, a reference, a file, a tagged union, or if it
has a field with a `Default`. They cannot hold a negative number, or a day
relative to today. The message names the list and not the field.

In addition, nothing can be imported from a file whose pattern has starting
rows, not even a type:

```text
import type { Item } from "../06-grocery-list/main.tsx";
```

```text
`items` of `default` declares starting rows, which only the entry pattern can do.
```

**Who is affected.** 09, 10, 12, 13, 15, 17, 18, 19, 20, 27, 34, 39, 40,
`tool-library`, `house-rules` and `medicines`. Several keep a second list only
for this reason. 40 could not reuse 06, 14 and 21 until their rows and handlers
were in files of their own.

**Cause.** A stated limit ("plain scalar fields"). It covers the type of the
row, and the guide reads as if it covered the values.

**What the examples do.** A second list that refers to the first, a text for a
day, and no starting rows where people or files are part of a row.

**Confirmed** by a second run for most cases. Repeated for an optional
`Principal`, for a negative number and for the import.

**Repair.** Accept a field that no starting row sets. Accept the import of a
type or a handler. Name the field in the message.

Notes: [b40](notes/b40.md), [b34-35](notes/b34-35.md),
[b38-39](notes/b38-39.md), [b26-27](notes/b26-27.md), [b14-15](notes/b14-15.md),
[b16-18](notes/b16-18.md), [b19-20](notes/b19-20.md), [p5a](notes/p5a.md),
[p8](notes/p8.md).

### 13. `cf-button` has a wrong name or none for a screen reader

**What happens.** A button whose text is computed keeps its first name, because
the page changes the characters in the text node that is there. After
three presses the page shows "Save practice at 84", and a screen reader says
"Save practice at 72". A button that appears later, under a condition, can have
no name. On a reviewed button with `discloses`, the name then has the new text
twice: `Yes to “Shoes stay in the hall. Always.”Shoes stay in the hall. Always.`

```text
<cf-button>{s.saved ? "Correct this night" : "Save this night"}</cf-button>
```

**Who is affected.** People who use a screen reader, in 06, 12, 15, 19, 24, 26,
28, 29, 35, 38, `bedtime-story` and `house-rules`, and in every pattern with
such a button. 35 and `house-rules` had the doubled name.

**Cause** (read, and traced in a browser). `_syncAriaLabel` in
`ui/src/v2/components/cf-button/cf-button.ts:154` copies the text into
`aria-label` in `firstUpdated` and on `slotchange` (lines 113-114). A change of
the characters in a text node fires no `slotchange`. For the doubled name
(read): while the old name is there, `client/src/render/described.ts` adds a
hidden copy of the disclosed text to the button. That changes the slot, and
`cf-button` copies both texts.

**What the examples do.** They set `aria-label`, which finding 2 then makes
risky, or use two buttons under two conditions. 28 has a native button, because
the title on it can be private.

**Confirmed** by several runs. A call of `_syncAriaLabel()` by hand repaired
both cases. `cf test` reads the text and finds the right name.

**Repair.** A `MutationObserver` with `characterData`, `childList` and
`subtree`, or no `aria-hidden` on the text, which makes the copy unnecessary.

Notes: [v11-13](notes/v11-13.md), [b11-13](notes/b11-13.md),
[b14-15](notes/b14-15.md), [b38-39](notes/b38-39.md), [v23-25](notes/v23-25.md).

### 14. `cf-button` and `cf-input` do not take part in a form

**What happens.** `<cf-button type="submit">` in a `<form>` does nothing when it
is pressed. In a form with two or more fields and no native submit button, Enter
does nothing either. Enter in a `cf-input` does not submit the form around it
even if that form has a native submit button; with a native `<input>` it does.
No message appears.

**Who is affected.** Everybody who uses a keyboard, in 04, 15, 38 (both forms),
`lent-things` and `quote-jar`. The note on levels 3 and 4 found one more form
with three fields.

**Cause** (read). `cf-button.ts:196-206` looks only for a `cf-form` around it.
HTML sends a form with several fields on Enter only if it has a submit button.
`cf-input` sends its own event `cf-submit` on Enter, which no form hears
(`ui/src/v2/components/cf-input/row.ts:785-797`).

**What the examples do.** Native `<input>` and `<button type="submit">`, with a
copy of the style of `cf-button`.

**Confirmed** by a second run for the button, and seen in a browser in four
patterns for Enter. The case of `cf-input` was run once in a browser. Repeated
for the test: `cf test` submits a form that no browser would submit.

**Repair.** Call `requestSubmit()` of the nearest form in both components, and
make `cf-button` a form control, so that Enter finds it. `cf test` could refuse
to press a form with several fields and no submit button.

Notes: [b02-04](notes/b02-04.md), [v14-15](notes/v14-15.md),
[vp12](notes/vp12.md), [vp34](notes/vp34.md), [f2](notes/f2.md),
[f3](notes/f3.md).

### 15. A date field loses what a person types

**What happens.** Somebody changes a date with the keyboard, and another day is
stored, without a message. In `job-hunt` 10 of 48 dates were wrong, in
`meter-readings` 8 of 30, and in `car-care` 5 of 30. The year begins again in
the middle and ends as 0027, or "01" becomes 12. If the handler also stores the
empty text, the field empties itself: `our-cat` lost 18 of 30 dates so.

```text
const setDay = handler<{ value: string }, State>(({ value }, s) => {
  if (value === "" || value < "1000") return;
  s.day = value;
});
<input type="date" value={s.day} onChange={setDay(s)} />
```

**Who is affected.** 09, 11, 12, 17, 20, `car-care`, `job-hunt`, `lent-things`,
`meter-readings`, `our-cat` and `savings-goal`. No field for a time went wrong.

**Cause** (run with real keys, 60 to 200 ms apart). The browser sends an event
for each part of a date: `""` while the day or the month reads 0, and the years
0002, 0020 and 0202 before 2027. If the handler ignores such an event, the field
and the page differ. The page then writes its own value back into the field, one
or two keys late, and what was typed of the year or the day is lost. A value
that only the tab has comes back in the same way. If the page sorts its rows by
the date, the row can also move, or leave the page, while somebody types.

**What the examples do.** A press opens the field and copies the day into a
value of the tab. The field shows the copy, so nothing changes it while somebody
types:

```text
shownDay: PerSession<Default<string, "">>;
const open = handler<void, State>((_, s) => {
  s.isOpen = true;
  s.shownDay = s.day;
});
{s.isOpen && <input type="date" value={s.shownDay} onChange={setDay(s)} />}
```

With this form 0 of 268 dates were wrong. Every other press that changes the day
has to close the field. A form with a button that saves can keep everything
except `""` in the tab, and refuse early years with the button. Then a day can
still go wrong, in 6 of 384 dates, but the field shows it and the button refuses
it.

**Confirmed** by more than 1,000 dates in Chrome on a busy computer. Phones and the
calendar of the browser were not tried. `cf test` cannot show it, because
`fills` sends one complete text.

**Repair.** The renderer does not write into a date field while it has the
focus. The guide shows the form above until then. An `onFocus` on an `input`
would make it shorter, and the compiler refuses it.

Notes: [job-hunt](notes/job-hunt.md) with a table of all fields,
[meter-readings](notes/meter-readings.md), [coordinator](notes/coordinator.md),
[p3a](notes/p3a.md), [b08-10](notes/b08-10.md).

### 16. No page can learn the day where its reader is

**What happens.** `utcDay` is the day in UTC. In California a page shows
tomorrow from 4 p.m. in winter. In Sydney the cat that was fed at 18:00 counts
as fed until ten or eleven the next morning, and a diary refuses "last night" as
a day in the future.

**Who is affected.** 09, 11, 12, 17, 21, 40 and `medicines`, and everybody who
is not near Greenwich. One reader listed it as a missing feature.

**Cause.** VIEW-33 in the specification has the time zone of the viewer as a
parameter of a query. No way for a pattern to read it was found.

**What the examples do.** 40 and `medicines` ask for a city. 11 and 12 accept
one day more than `utcDay`. The others state the fault in a comment.

**Confirmed** by runs of several patterns, in tests with a moved clock and in a
browser.

**Repair.** `viewer` gets a day or a zone, as `utcDay` is given today.

Notes: [b08-10](notes/b08-10.md), [v11-13](notes/v11-13.md),
[v40](notes/v40.md), [meds](notes/meds.md), [b16-18](notes/b16-18.md).

### 17. Live values are lost in four ways

**What happens.** `Presence` shows who is on a page now. Four separate faults:

| | Fault | Shown by | Cause |
| --- | --- | --- | --- |
| a | A handler that changes or only reads a stored value, and writes a live one, writes nothing, on every page with a title or a computed link. So a mark does not go away, or never appears | second run, 4 of 4 presses, and twice for a handler that only reads | read: such a page gets finished views (`checked_destinations`, `core/server/src/exec_core/demand.rs:139`), the browser cannot run the handler (`core/exec/src/client/mod.rs:3885`), and the server's result leaves out live fields (`core/exec/src/client/session.rs:276, 345`) |
| b | `{s.steps.length}` beside `{present(s.at).length}` makes each press that writes `s.at` fail | second run | not found |
| c | A page that is slower than the server does not show who is already there | second run, 6 of 6 and 5 of 5 loads on a browser slowed six times | read, not traced: `client/src/presence/mod.ts:196-198` drops a message for a room that is not registered yet, and `client/src/driver/engine.ts:511-513` what comes before the view |
| d | The first value of a page is sometimes never sent | 2 of 8 and 4 of 16 rounds | not found |

**Who is affected.** 25, the only example about `Presence`. `pixel-canvas` left
it out after strokes disappeared. Nearly every pattern has a title, so (a) is
the normal case.

**What the examples do.** 25 leaves the mark of a cook until the next step, and
shows no number of cooks. It takes the name of a cook from the event, because a
handler that looks the name up in the stored list loses the mark. So a page that
somebody else wrote can send any name.

**Confirmed** as the table says. `cf test` passes in every case.

**Repair.** For (a), return the live writes of the server's run to the browser,
or report them. For (c), keep the last message for an unknown room until it is
registered. Several open pull requests let the browser run more handlers, #11786
and #11802 among them. Their descriptions do not mention live values, and
whether they change (a) was not tested.

A deployment made by `cf init` relays no live values at all and does not say so
(see [Command line](#command-line)).

Notes: [v23-25](notes/v23-25.md), [b23-25](notes/b23-25.md),
[p5b](notes/p5b.md), [q3](notes/q3.md).

### 18. Parts that work in a test are missing or do nothing in a browser

**What happens.** A part is a pattern used as an element. These compile and pass
`cf test`:

| Case | In the browser | Found in | Confirmed |
| --- | --- | --- | --- |
| A part binds a verb and passes it to a part inside it | A press changes nothing, without a message | 40 | second run |
| A part calls a verb of an instance that it was given | "This action does not accept what the page sent." | 29 | second run |
| A part has a `PerSession` field and gets a list of the page, and the browser draws the parts | The part is missing | `reading-digest` | second run |
| A chosen pattern has a `PerSession` field, and the page also shows an instance | All chosen patterns are missing | 29 | no |
| A chosen pattern has a `PerSession` field without a default | The part is missing | 29 | no |

**Who is affected.** 29, 40 and `reading-digest`, and everybody who splits a
page with controls into parts.

**Cause.** For the third case, `slots` and `draws_parts` in
`core/server/src/directory/application/bindings.rs:284, 346` decide whether the
server or the browser draws the parts (read). An author cannot see which one
does, and a small change of the page can change it. The other causes were not
found.

**What the examples do.** The page owns the fields and passes a `Verb`.

**Repair.** #11594, a draft, adds a notice of the compiler for the third case.
#11817 changes which pages the server draws. Whether it repairs the case was not
tested.

Notes: [b40](notes/b40.md), [b28-30](notes/b28-30.md),
[v28-30](notes/v28-30.md), [vp67](notes/vp67.md), [p7](notes/p7.md).

### 19. The editor offers attributes that the compiler refuses

**What happens.** `dom.d.ts` declares many attributes that the compiler refuses
with `invalid attribute NAME`. No document lists what works, for attributes,
elements or style properties. The message does not say whether the name or the
value is wrong.

Refused, among others: `inputMode`, `maxLength`, `min`, `max`, `step`,
`checked`, `spellCheck`, `tabIndex` and `autoFocus` on a native `input`;
`selected` on an `option`; `src` on `cf-avatar`; `stroke-dasharray` in a
drawing; the elements `figure` and `mark`; the styles `touch-action`,
`accent-color`, `writing-mode`, `align-content`, `place-content`, `list-style`
and `repeat(auto-fit, minmax(min(100%, 19rem), 1fr))`. `cf-select` was refused
in every form that was tried.

**Who is affected.** 03, 04, 11, 13, 17, 19, 20, 21, 22, 31, 38, 39, 40,
`savings-goal` and `reading-digest`. Readers asked for the list. People on a
phone get letters instead of digits, and no field limits the length of a text.

**Cause** (read). The accepted names are in `base/pattern-language/src/dom.d.ts`
for the editor, and in `core/compiler/src/table.rs` and `core/verify/src/css.rs`
for the compiler. The two differ.

**Confirmed** by second runs. The attributes of `input` and `$value` of
`cf-select` were repeated.

**Repair.** Generate the types, the table and a page of the documentation from
one source, and name the accepted attributes of the element in the message.

Notes: [b02-04](notes/b02-04.md), [b38-39](notes/b38-39.md),
[b11-13](notes/b11-13.md), [b19-20](notes/b19-20.md), [b31-33](notes/b31-33.md),
[p3a](notes/p3a.md), [p7](notes/p7.md), [v08-10](notes/v08-10.md).

### 20. Two people or two quick presses undo each other or count twice

**What happens.** Three forms of a handler go wrong, always with the same
button:

- `item.done = !item.done` turns over what the row holds when the server runs
  it. Two people who tick the same row at once leave it unticked.
- A button that sends the sum `kg + 2.5` sends the same sum again if it is
  pressed twice before the page is drawn. Four clicks 20 ms apart counted once.
- A handler that adds a row, draws a name or asks a model does so twice for a
  double click. In 32 and 33 two quick presses made two requests to the model,
  which cost money.

A fourth case looks like the second form and has another cause. In 10 a handler
changes only fields of the tab and adds to the stored number. Three presses 70
ms apart added too little in 16 of 20 rounds if the handler contained a call of
a helper that writes the same fields, even though that call never ran. With the
same lines written out, all 20 rounds were right.

**Who is affected.** 06 and 07 for the first form, and 10 and 38 for the second.
For the third, these patterns have a check in the handler that ignores the
second event:

- 11, 16, 17, 18, 19, 21, 22, 23, 24, 28, 29, 30, 32, 33, 37, 38, 39 and 40
- `bedtime-story`, `car-care`, `chord-sheet`, `family-tree`, `lent-things`,
  `pixel-canvas`, `potluck`, `quote-jar`, `reading-digest` and `word-of-the-day`

With the first two forms, these are 31 patterns. These patterns of the
repository have the first form on values that look shared (read only):
`apps/project-list`, `apps/habit-tracker`, `product/primitives/check-list`,
`examples/counter/list.tsx`, `note.tsx` and `pieces.tsx` of `system/fabrichat`,
and `showcase/line-4-is-bruno/handlers.ts`.

**What the examples do.** A tick sends the new value, `tick({ item, done:
!item.done })`, and the handler stores it, `item.done = done`. A counter sends
the step, and the handler adds it to the stored number. A press that must count
once sends a number that the page showed, and the handler ignores it if the
stored number has gone on: `if (attempt !== s.attempt) return;` (32).

**Confirmed** in a browser on a server: with two browsers for 06 in two notes,
by one run each for 10 and 38, and with a count of the requests for 32 and 33.
For the others the check in the source is the only record. The fourth case was
run in a browser, with both forms in turn on one server; `cf test` shows no
difference.

**Cause of the fourth case.** Not known. The compiler gives the two forms
different plans: they differ in what the handler is said to read and write, and
in the event of the button (compared with `commonfabric-compiler --compare`).
CLIENT-141 would explain the loss
without a message (read, not traced): a press waits if the page computed one of
its arguments from a field that an unanswered press can change. If the argument
has changed after the answer, nothing is sent, and for the same control with the
same arguments nothing is said. This applies only if the browser does not run
the handler by itself. So the question is whether `event_prediction`
(`core/compiler/src/lower/view.rs:390-460`) decides differently for a handler
with a helper.

**Repair.** State the three rules in one place in the guide, and change the
patterns above, which authors copy. Compare the plans of the two forms of 10.

Notes: [coordinator](notes/coordinator.md), [v05-07](notes/v05-07.md),
[v08-10](notes/v08-10.md), [v38-39](notes/v38-39.md), [q1](notes/q1.md).

### 21. A text that is typed for one row is saved with another

**What happens.** Somebody types a line for one row, does not send it, and
chooses another row. The line is still in the field, and "Save" stores it with
the other row. The same happens without a press of their own: if somebody else
removes the row, the page shows the next one under the same text. In 10 the name
that Ada typed for "Rowing" went to "Squat" when Ben removed "Rowing".

```text
const row = s.open ?? s.rows.at(0);
<cf-message-input oncf-send={(e) => add(s)({ row, text: e.message })} />
```

**Who is affected.** 10, 38, `family-tree`, `interview-practice`,
`keep-in-touch`, `quiz-night` and `school-timetable` stored a text with the
wrong row. In 39, `choir` and `house-rules` a text was lost without a message.
All ten had passed their tests and a check in a browser before.

**Cause.** The renderer keeps an element if the page has the same element in the
same place, and the field keeps what was typed. A stored `PerSession` draft has
the same fault, because it does not know its row. In `house-rules` the field
shows the stored text, so the new words of another person replaced what somebody
was typing.

**What the examples do.** Each row gets a field of its own:

```text
{s.rows.filter((one) => one === row).map((one) => <cf-message-input … />)}
```

`[row.id].map(…)` looks the same and does not help. A stored draft is saved
together with its row and used for that row only. A form that changes a stored
text works on a copy, taken when it is opened. If somebody else can change the
row that the page shows, a stored draft needs both, the row beside it and a field
for each row. With the row alone, the next key stored the whole text for the new
question in `interview-practice` and `quiz-night`.

**Confirmed** in a browser with real keys, before and after each repair, with
two people where another person is the cause. `cf test` shows the fault for a
stored draft only.

**Repair.** Say in the guide when an element is kept, and give an author a `key`
or something like it. An example with "a card for the chosen row" belongs in the
guide, because this page is so common.

Notes: [keep-in-touch](notes/keep-in-touch.md) with six forms that were tried,
[interview-practice](notes/interview-practice.md).

## All other findings

The third column says how the finding was checked: "twice" by a second run,
"repeated" for this report, "once" by one run, and "read" in the source or the
documents only.

### Compiler and language

| Finding | What to do instead | Checked | Note |
| --- | --- | --- | --- |
| The compiler stops at the first error, so each further error needs another run | `deno check` lists all errors of TypeScript | once, ten readers | [readers](notes/readers.md) |
| Only a number, a flag or a text in quotation marks works as a constant at the top of a file. A list, a record, a theme object, a text in backticks and `24 * HOUR` are refused where they are used (01, 05, 13, 19, 35). The message is that of finding 3. "Smallest Button Retheme" in `style.md` shows such a constant and does not say where it goes | a `switch`, or a function that returns the list | twice, repeated | [pilot](notes/pilot.md), [b05-07](notes/b05-07.md), [b11-13](notes/b11-13.md), [b19-20](notes/b19-20.md), [v34-35](notes/v34-35.md) |
| Renaming an output, moving a handler to another file, or changing a view stops the next `cf save` (02, 06, 14, 21, 38). The message speaks of `derivedSites` and `templates`, and each answer names only one section. 38 needed 16 flags | pass each `--rename`, or use a new space | twice for 02 and 38, once for the others | [b02-04](notes/b02-04.md), [b38-39](notes/b38-39.md), [b21-22](notes/b21-22.md), [v40](notes/v40.md) |
| A page cannot read the outputs of a pattern that it applies if that pattern has a view, although LANG-58 says so (26) | compute the value in a shared function | twice, repeated | [b26-27](notes/b26-27.md) |
| The same part cannot stand twice in a view: `indistinguishable applications, use separate declarations` | `const a = Plant(…)` and `{a[UI]}`, or a `map` | twice, repeated | [b26-27](notes/b26-27.md) |
| An optional `Verb` input does not compile, although LANG-56 allows it (26): `unresolved event handler` or `unexpected call` | a flag beside a required verb | twice, repeated | [b26-27](notes/b26-27.md) |
| A handler cannot be bound to the row of a list, although LANG-93 and LANG-111 say so | send the row with the event | twice | [b26-27](notes/b26-27.md) |
| A function, or a `const` used as a child, cannot hold JSX, although LANG-52 says so: `return JSX for UI`, which is what the function does (16, 21, 22) | a part, or a computed text | twice, repeated | [b16-18](notes/b16-18.md) |
| `Members<Interface>` can only be empty. No operation of the server adds an entry, but the types and DATA-69 promise `push` (28). In the repository only FabriChat declares one | rows with an `InstanceRef` field | twice, and read | [b28-30](notes/b28-30.md) |
| `.length` of a `Members` list gives `OperandType` at the whole pattern | none | twice | [b28-30](notes/b28-30.md) |
| `PatternRef.bind` refuses a number, a text, a row and an instance made in the same event, with `invalid` and only on a server (29). DATA-73 allows them | bind an instance from an earlier event | twice | [b28-30](notes/b28-30.md) |
| A pattern named as a value is taken for a constant: `cannot capture Tally` | `Tally.bind({})` in the field of the pushed row | once | [b28-30](notes/b28-30.md) |
| `moveBefore`, `insertBefore` and `insertAfter` are typed and not implemented: `write one value` | `moveAfter` | twice, repeated | [b28-30](notes/b28-30.md) |
| A request that uses the answer of another request does not compile: `UndeclaredQueryInput` (31) | store the first answer with `once`, which finding 9 can prevent | twice, repeated | [b31-33](notes/b31-33.md) |
| A `const` above the `return`, even an unused one, stops `generateText` in a `map` over rows (`reading-digest`) | no constants in such a pattern | twice | [p7](notes/p7.md) |
| A file with a handler cannot give a pure function to a pattern with another state: `handler and pattern disagree about policies or scope` (34, 35) | a file without handlers | twice, repeated | [b34-35](notes/b34-35.md) |
| A page cannot pass its rows to a part that has a default for them, so one pattern cannot be both a page and a part (40) | write it as a part | twice | [b40](notes/b40.md) |
| `export default pattern(…)` cannot be used as a part or called in a handler: `unresolved value declaration` | `export const Part = pattern(…)` | twice | [v31-33](notes/v31-33.md), [b28-30](notes/b28-30.md) |
| A part in a list that a condition chooses is refused: `missing child application site` or `duplicate mounted child position` (`day-plan`) | put the condition around two lists | once | [nest](notes/nest.md) |
| `main.tsx:1:1 work budget exhausted` counts the copies that a written-out list makes, 90 for three nested ones. It names neither the list nor the limit (`family-tree`, 14) | store the outer list as rows | once, and read | [nest](notes/nest.md), [p4b](notes/p4b.md) |
| A reviewed control under a condition gives `InvalidEventBinding` (35) | put all three attributes on the control | twice | [b34-35](notes/b34-35.md) |
| A computed text in `discloses` gives `1:1 a disclosed value must fill a hole in the same template` (37) | one `const` in both places | twice | [b36-37](notes/b36-37.md) |
| A reviewed button refuses a row from a computed list, and its message leads nowhere (`house-rules`) | map the stored list | twice | [p8](notes/p8.md) |
| A reviewed control cannot send a counter that it does not show | show it, or leave it out | once | [v34-35](notes/v34-35.md) |
| `throw new Error(…)` takes only a literal text, so a refusal cannot name the row or the number (05), and the message cannot come from a function (15) | a fixed sentence, and the exact one on the page | twice, repeated | [b05-07](notes/b05-07.md), [q1](notes/q1.md) |
| A union is not narrowed after `if (value === "author")`, after two kinds with `\|\|`, or after an early `return` (08, `savings-goal`, `car-care`): `String is not assignable to Enum` or `unknown field` | one test for each case, or a `switch` in a function | twice for the first and third | [b08-10](notes/b08-10.md), [p3a](notes/p3a.md), [p3b](notes/p3b.md) |
| A rows list with an optional reference in only some records, or a condition around a press, gives `write a string enum or tagged record union` | a list for each kind, and a condition around the control | once, and twice | [p3a](notes/p3a.md), [p2](notes/p2.md) |
| Negative numbers are refused as a default: `write a scalar type` (19, 40) | store the opposite sign | twice, repeated | [b19-20](notes/b19-20.md) |
| A missing import of a type reads `unsupported type Garment; write a concrete type` | `deno check` | once | [b31-33](notes/b31-33.md) |
| A function that changes a local record is refused as one "that writes state" (23) | build a new record | once each, in two notes | [v16-18](notes/v16-18.md), [v23-25](notes/v23-25.md) |
| A second list of the same rows makes the rows read-only, and the message names neither list (`message-in-a-bottle`) | a `PerUser` field in the row | once | [vp8](notes/vp8.md) |
| `Expected InstanceRef, but received InstanceRef` for a part that asks for fewer members | one exported type for both | twice | [p8](notes/p8.md) |
| `JSON.parse` of a text that is no JSON can only refuse the whole event (19) | a button "Read it" | twice | [b19-20](notes/b19-20.md) |
| No index finds a row by a `Temporal.PlainDate` (12) | store the day as a text | twice | [b11-13](notes/b11-13.md) |
| `disambiguation: "later"` is refused, so the second 02:30 of a night cannot be chosen (20) | a comment | once | [v19-20](notes/v19-20.md) |
| A comparator cannot read the state | one `toSorted` for each order | once | [v08-10](notes/v08-10.md) |
| `encodeURIComponent`, `localeCompare`, `toLocaleString`, `Math.PI`, `Math.sin` and `\p{L}` in an expression do not exist. Some messages name `Binding` | see the list for the guide below | twice for most | [b31-33](notes/b31-33.md), [b26-27](notes/b26-27.md), [b14-15](notes/b14-15.md), [p4b](notes/p4b.md), [v31-33](notes/v31-33.md) |
| A short call of a regular expression costs 1,700 to 2,000 units, and `includes` 66. On an array of 100 numbers `includes` costs about 100 for each element, and `has` of a `Set` almost nothing (19, `family-tree`) | `split`, `includes` on a text, a `Set` | twice | [b19-20](notes/b19-20.md), [p4b](notes/p4b.md) |
| A conversion of a local time to a zone costs about 12,000 units, and the other direction 700 (20, `medicines`) | convert in the handler and store milliseconds | twice | [b19-20](notes/b19-20.md), [meds](notes/meds.md) |
| An event that holds a tab field has room for about half of its 65,536 bytes of text (`reading-digest`) | keep the first 10,000 characters | once | [vp67](notes/vp67.md) |
| A handler that reads a whole list stops working after months (`bedtime-story`, 205 pages) | `slice(-12)` before reading | once, on a server | [vp67](notes/vp67.md) |
| A list with limited readers and more than 4,096 rows closes the page for whoever can read the list, if the view passes a `slice` of it to a function. `slice(-50).map(…)` in the view, a list without limits, and a viewer outside the role open. Seen in `cf test` only | stop at 3,500 rows | twice, repeated | [p5b](notes/p5b.md) |
| In `cf test`, an output can be refused while its page opens: in `savings-goal` at 149 payments, and the page held 1,123. An agent that reads the output sees it, and the person does not. Not tried on a server | return the stored rows and not texts made from them | once | [vp35](notes/vp35.md) |
| A page of a list cannot start at a computed place: `Use at most one scalar input per list slice bound` | `slice(s.passed).slice(0, 12)` with a stored number | once | [vp35](notes/vp35.md), [p5b](notes/p5b.md) |
| `filter` with a condition inside goes through the whole list, also if the condition is false for every row (`tool-library`) | the condition outside, with `find` | once | [vp35](notes/vp35.md) |
| `searchText` takes only an input as its query and a literal for `prefix`: `use an input or literal list argument` (17) | store the words to search for in a field of their own | once | [size-06-20](notes/size-06-20.md) |
| `new Map(rows.map((r) => [r, r.kind]))` with a union gives `give each record a distinct literal tag` | fill a typed `Map` in a loop | once, repeated | [size-06-20](notes/size-06-20.md) |
| A `PerUser` list of `InstanceRef` cannot be assigned: `An array of InstanceRef is not assignable to a mutable array of InstanceRef` (28) | keep a mark in the shared row | once, repeated | [f3](notes/f3.md) |
| The key of a `once` call stays used after `cf recover`, so the event is not sent when a counter reaches the same value again (`flat-hunt`) | a random number as the key | twice, on a server | [flat](notes/flat.md) |
| Smaller refusals: `push` with a spread, a callback that returns early, a function that returns a `Map` or `Set`, a loop over a `Set`, `Array.from({ length })`, a method after `?.`, `String(n ?? "")`, a child without inputs, a record with one more field | each note has the form that works | twice for most | [b11-13](notes/b11-13.md), [p4a](notes/p4a.md), [p4b](notes/p4b.md), [b36-37](notes/b36-37.md), [b31-33](notes/b31-33.md), [p3b](notes/p3b.md), [b34-35](notes/b34-35.md), [vp67](notes/vp67.md) |
| `import type` in both directions between two files is a `cyclic import` (`meter-readings`) | put the types in a file of their own | once | [meter-readings](notes/meter-readings.md) |
| `cf save` calls a version with one more value in a union of a tab field `Incompatible upgrade` (`keep-in-touch`) | a new field | twice | [keep-in-touch](notes/keep-in-touch.md) |

### Views and components

| Finding | What to do instead | Checked | Note |
| --- | --- | --- | --- |
| `cf-code-editor` cannot be read in dark mode: light text on `background:white`, `client/src/bindings/surface.ts:57` (17) | `cf-theme` with `colorScheme: "light"` and a text color | twice, and read | [b16-18](notes/b16-18.md) |
| A drop is refused if the page took the row with `find`, or with `at` on a page with a title. The page blames the "space's policy" (14). Probably `shown_row`, `core/exec/src/client/mod.rs:3381` | also draw the row in a `map` with a drag source | twice, and read | [b14-15](notes/b14-15.md) |
| A second drag with the mouse does nothing if the first one selected the text (14). `cf-drag-source/row.ts:79-83` prevents selection only for touch | `style="user-select:none"` | twice, and read | [b14-15](notes/b14-15.md) |
| A press on a reviewed `cf-button` with a long text never counts, because the button does not wrap and is partly hidden (37). `cf-button/styles.ts:106` | a `span` with `white-space:normal` inside | once, and read | [v36-37](notes/v36-37.md) |
| `<select value>` is empty if its options come from a list (19) | write the options out | twice | [b19-20](notes/b19-20.md) |
| A `select` with a fixed value keeps the last choice (`seating-plan`) | a tab field and a button | once | [p6](notes/p6.md) |
| A `cf-theme` with a `theme` under a condition gives `InvalidBinding` at the whole pattern (32) | put the condition inside the theme | twice, repeated | [b31-33](notes/b31-33.md) |
| `data-pending-text` does nothing inside a `cf-theme`, `label`, `h1` or `role="status"` (23). `client/src/render/pending.ts:205` lists the elements that it accepts | put the text outside the theme | twice, and read | [b23-25](notes/b23-25.md), [v23-25](notes/v23-25.md) |
| An instance that only a `PerSession` field names cannot be shown, and later presses are refused (28) | a `PerUser` field | twice, repeated | [b28-30](notes/b28-30.md) |
| A press is refused with `invalid` if its handler reads a `PerSession<Confidential<…>>` field and also writes a stored field that is no list, or first reads a stored row that the browser lacks (`choir`). `cf test` passes. The browser leaves the private value out of the event, `core/exec/src/client/mod.rs:2909-2927`, and `knew_reads`, `core/exec/src/client/tab_lists.rs:662`, refuses it. #11260 keeps this | a `PerUser` field, or the text as an argument of the press | repeated, 5 tries for each of 20 forms, and read | [choir](notes/choir.md) |
| The page stopped with "Row client delivery backlog exceeded" and did not recover (`potluck` after two events, `pixel-canvas` at 30 events a second). `client/src/host/row-client-host.ts:3352` | reload | once each. For `potluck` it did not come back in two further checks | [p5a](notes/p5a.md), [p5b](notes/p5b.md), [v19-20](notes/v19-20.md) |
| Every filled `cf-input` has a green border, also with `error` (03, 08). `cf-input/row.ts:363` has no condition | a native `input` | twice, and read | [b08-10](notes/b08-10.md), [b02-04](notes/b02-04.md) |
| `cf-button` appears twice to a screen reader after a press with the mouse | none | twice | [b02-04](notes/b02-04.md) |
| `cf-code-editor` has 18 rows and a monospace font, and no attribute changes them (17) | none | once | [b16-18](notes/b16-18.md) |
| `cf-code-editor` shows an empty shape for another writer without `profiles`, and two text fields with `role="textbox"` | leave the role out | twice for the second | [v16-18](notes/v16-18.md), [b16-18](notes/b16-18.md) |
| A field keeps a value that the handler refused, and does not say that it is not stored (`home-inventory`, `lent-things`) | open the row again | twice | [p2](notes/p2.md) |
| The first change of a `Text` by a handler fails in a new instance (17). The press changes nothing, the page shows "Row session closed", and the server logs `fenced: Missing text row`. If the handler also changes another field, the page blames the "space's policy". `applyChanges` fails in the same way. After somebody has typed into the editor, or after the same call with `cf call`, it works. The draft #11669 describes the cause and a repair. `cf test` passes, which was repeated | 17 no longer changes a text by a button, so an entry can be continued and not corrected | once in a browser, with both builds | [f5](notes/f5.md) |
| A second `onSubmit` on an element around a form never runs. The compiler accepts it, and nothing reports it | one handler on the form and one on its button | once, in a browser | [f1](notes/f1.md) |
| In a row with `align-items:center`, a `<details>` that opens moves its summary up, and a button inside comes under the pointer. A double click then pressed "Remove" | `align-self:start` | once, in a browser | [f4](notes/f4.md) |
| `cf-message-input` ignores a blank text without a message (26) | none | once, and read | [v26-27](notes/v26-27.md) |
| A page cannot be painted on with a finger: no `touch-action`, pointer capture, `onPointerCancel` or `onPointerLeave`. A button that is let go outside the element is never reported, and an event has no `buttons` (`pixel-canvas`) | tap, and end the line on the first `onPointerMove` of an element around the paper | twice | [p5b](notes/p5b.md), [vp5](notes/vp5.md) |
| `cf-avatar` refuses each form of a picture, and cuts an emoji in half (21, 22). With such a name on the page, the snapshot of a browser tool did not return (`tool-library` and the patterns beside it) | an `img` in a condition | once each | [b21-22](notes/b21-22.md), [v21-22](notes/v21-22.md), [vp35](notes/vp35.md) |
| An instance that a handler created shows no title in the shell (27) | none | twice | [b26-27](notes/b26-27.md) |
| A link to an instance has no `href` in the page | none | once | [v26-27](notes/v26-27.md) |
| A typed address that a button stores never becomes a link (`reading-digest`). "Show a destination" states the rule, and neither the test nor the console reports it | a field whose own event stores it | once | [p7](notes/p7.md) |
| `isUnavailable` about a query of an instance that the viewer may not read closes the part or the page (30). Two sections of the guide disagree | ask about a plain field first | twice | [b28-30](notes/b28-30.md) |
| A page cannot tell a removed instance from a closed one | none | twice | [p6](notes/p6.md) |
| `cf-drag-source` shows the text of `type` beside the pointer, and `cf-drag-end` comes before `cf-drop` | an emoji as `type` | once | [b14-15](notes/b14-15.md) |
| `cf-keybind` listens only near the focus, and refuses `key` (18) | `code`, and a card that keeps the focus | once | [b16-18](notes/b16-18.md) |
| `cf-checkbox` gets narrow beside a long label (07). `cf-checkbox/row.ts` has no `flex-shrink` | none | once, and read | [v05-07](notes/v05-07.md) |
| The slider of `cf-input` ignores the tint (38). A native slider goes only from 0 to 100 | none | twice | [b38-39](notes/b38-39.md) |
| `cf-button` takes no `aria-expanded`, and `aria-pressed` takes a boolean there and a text on a native button | `aria-pressed` | twice, and once | [p3b](notes/p3b.md), [b31-33](notes/b31-33.md) |
| A checkbox in Markdown can be ticked and nothing is stored | none | once | [v16-18](notes/v16-18.md) |
| A path with an empty `d` gives a warning in the browser only (`score-pad`). `client/src/render/svg.ts:83` | `M0 0` | twice | [p1](notes/p1.md) |
| `cf-file` takes no label, `accept` or limit to one file (39) | check in the handler | twice | [b38-39](notes/b38-39.md) |
| `cf-input` has no `onChange`, and the message reads as if the event were empty | `oncf-change` | twice | [b34-35](notes/b34-35.md) |
| A list that only grows makes each press slower: 1,000 turns took 290 to 390 ms, an empty list 35 to 130 (40) | delete old rows | once | [v40](notes/v40.md) |
| A press can miss when another person's change moves the page (22) | keep the height of rows | once | [v21-22](notes/v21-22.md) |
| A list that is sorted by what a press changes moves the next row under the pointer (`flat-hunt`) | sort by something that no press changes | once | [flat](notes/flat.md) |
| A private value shows as the middle of a slider, which looks like a value (38) | none | once | [private-profiles](notes/private-profiles.md) |
| A press shows only after the answer of the server if a part of the page gets the list, or names from `nameOf` (`find-a-date`) | draw the list in the page | twice | [find-a-date](notes/find-a-date.md) |
| A button that becomes `disabled` after its press loses the focus of the keyboard (`four-in-a-row`) | refuse in the handler instead | once | [four-in-a-row](notes/four-in-a-row.md) |
| "This action is not allowed by the space's policy." for a field that sends its row in the event (`quiz-night`), while `cf test` passes. The cause is not known | take the row from `filter(…).map(…)`, or find it in the handler | once | [keep-in-touch](notes/keep-in-touch.md) |

### Styles

| Finding | What to do instead | Checked | Note |
| --- | --- | --- | --- |
| A number such as `1.6e-8` inside `calc()` closes the page for everybody (`quiz-night`). CSS allows it | round the number | once on a server, repeated | [p5b](notes/p5b.md) |
| `style={on ? "color:red" : "color:blue"}` is refused: `invalid attribute style` (05) | a function, or a template text | twice, repeated | [b05-07](notes/b05-07.md) |
| `position:sticky;top:0` puts an element behind the bar of the shell, 54 px on a phone and 57 px on a desktop (14, 40). No variable gives that height | do not stick | once each | [v40](notes/v40.md), [v14-15](notes/v14-15.md) |
| A page without `width:100%` is as narrow as its content, and a grid without `minmax(0, 1fr)` wider than a phone (16, 10, 13) | state both | once | [b16-18](notes/b16-18.md), [v08-10](notes/v08-10.md), [v11-13](notes/v11-13.md) |
| The shell breaks words anywhere, also between a number and its unit (`coffee-ratio`). `shell/src/row/navigation.ts:106` | `white-space:nowrap` | once, and read | [vp12](notes/vp12.md) |
| In dark mode no theme variable has the color of the page (14) | none | once | [v14-15](notes/v14-15.md) |
| A drawing takes no `style`, and no dashed line | style an element around it, and dots from short lines | twice, and once | [b02-04](notes/b02-04.md), [p3a](notes/p3a.md) |
| A style takes no gradient, and not the width of one border (`medicines`) | `border-left:0.5rem solid …` | once | [vp9](notes/vp9.md) |
| A ghost `cf-button` with one character is small: 34 by 40 pixels with `size="lg"` | none | twice | [b05-07](notes/b05-07.md) |

### Tests

| Finding | What to do instead | Checked | Note |
| --- | --- | --- | --- |
| A predicate takes comparisons of numbers and little else: no `includes`, `endsWith`, `rows[0]`, `p[0]` or comparison with a person (09, 11, 16, 24, `pixel-canvas`) | compare the whole value | twice | [b16-18](notes/b16-18.md), [b11-13](notes/b11-13.md), [b23-25](notes/b23-25.md) |
| A test file takes no constant, no helper, no `repeat` and no `Array.from`, so a limit for a long text or for many rows is hard to test (16, 19, `savings-goal`) | write the text or the rows out, or send an event that adds many | once, and twice for a selector | [v19-20](notes/v19-20.md), [b23-25](notes/b23-25.md), [vp67](notes/vp67.md), [vp35](notes/vp35.md) |
| A test cannot send `NaN`, or an event with a tagged union such as `{ role: { kind: "partner", of: 16 } }`: `unsupported or ill-typed pure test expression` | give a copy of the pattern a handler that writes the value | once | [q4](notes/q4.md) |
| The message of a refusal is printed as numbers: `Handler([78, 111, …])` | decode by hand | twice | [b08-10](notes/b08-10.md) |
| `fills(…).refused(…)` is refused (09, `home-inventory`) | export the handler and send | twice, repeated | [b08-10](notes/b08-10.md), [vp12](notes/vp12.md) |
| `presses(…).refused(…)` works, but the types in `testing.ts` do not have it | ignore the editor | twice | [b19-20](notes/b19-20.md) |
| A `cf-checkbox` with `oncf-change` is not found (27, `garden-year`) | `role="checkbox"` and `onClick` | twice | [v26-27](notes/v26-27.md), [vp34](notes/vp34.md) |
| No test can state that a read is refused (36) | `cf read`, or a part that shows `isUnavailable` | twice | [b36-37](notes/b36-37.md), [p8](notes/p8.md) |
| A limit is reported at the step that reads the view next, not at the cause | add a step after the last row | once | [b19-20](notes/b19-20.md) |
| `mock` turns an unknown error name into `Connector`, and no list of names exists | read the source | once | [b31-33](notes/b31-33.md) |
| A test cannot press the submit button of a form, and a form needs `role="form"` | press the form | once, and twice | [vp12](notes/vp12.md), [b02-04](notes/b02-04.md) |
| A test cannot state what `ctx.random()` returns (05) | many seeds | once | [v05-07](notes/v05-07.md) |
| A test cannot import a second pattern from the entry's file, or from a file without a default | one file for each pattern | once | [b28-30](notes/b28-30.md) |
| A part that takes a row with a `PerUser` field cannot be tested alone: `unsupported nested scope on mine` (`flat-hunt`) | test it in the page | once, repeated | [flat](notes/flat.md) |
| A person can be an input and not a field of an event | `({ read }) => …` | once | [vp8](notes/vp8.md) |
| `refused("role")` fails if the handler throws first | send an event that the handler accepts | once | [v38-39](notes/v38-39.md) |
| `control("region", …)` does not find a labeled `section` | none | once | [p5b](notes/p5b.md) |
| A test has to write out a field with a default in a starting row | write it | once | [v26-27](notes/v26-27.md) |
| `cf test` passed a version of `family-tree` that the server refused with `work budget exhausted` | install before a commit | once | [keep-in-touch](notes/keep-in-touch.md) |
| `deno check` knows `refused` after `sends` and `reviews` and not after `presses`, which the compiler accepts. `base/pattern-language/src/testing.ts` lacks it | nothing; the test runs | twice, and read | [b38-39](notes/b38-39.md) |

### People and privacy

Findings about who can read what are in [their own
section](#security-and-privacy).

| Finding | What to do instead | Checked | Note |
| --- | --- | --- | --- |
| A handler that has read a private name cannot store anything that everybody may read, not even another name that the person typed (21, 22, 23, 36 to 39) | use the typed name without reading the profile | once | [v21-22](notes/v21-22.md) |
| `Join` offers "Join as Ben" to somebody with a private profile, and the button always fails. A pattern cannot find out that a value is private (40) | a field for the name | once | [v40](notes/v40.md) |
| A reviewed press does not release a person's own private text, although statement 5 of `runtime-layers.md` lists it (36). #11462 and #11472, both drafts, add parts of the kernel for it | write the text again | twice, repeated | [b36-37](notes/b36-37.md) |
| A public flag beside a private text refuses the whole event, and the message does not name the field (`message-in-a-bottle`) | an event of its own | twice | [p8](notes/p8.md) |
| "The writer, or whoever is in the group now" cannot be declared for one row (36) | two copies | twice | [b36-37](notes/b36-37.md) |
| A program cannot read the rows that its person may read, if one row is withheld (36) | none | twice | [b36-37](notes/b36-37.md) |
| A private row cannot refer to a row of a public list under `listWithSkip` (36) | store the name and the principal | twice | [b36-37](notes/b36-37.md) |
| An optional field that the offer lacks makes a wish read as absent, without a message | export every field | once | [v21-22](notes/v21-22.md) |
| About ten patterns each declare `ProfileView` and the check of its person | export both from the package | read | [b21-22](notes/b21-22.md) |
| When a shared row is removed, the `PerUser` rows of others that refer to it stay, and nobody can remove them (18) | filter with a `Set` of the shared rows, or with `includes` if there are few | once | [v16-18](notes/v16-18.md) |
| After `cf undo`, the row of an event is gone, and its entry stays in a list that a later event has extended. In `flat-hunt` the list then said that all had rated, and a rating was missing | the next handler repairs the list | twice, on a server | [flat](notes/flat.md) |
| After an owner has changed a role, a press is refused, and `cf call` of the same verb is not (`message-in-a-bottle`) | none | once, cause not found | [vp8](notes/vp8.md) |
| The button "Public profile" shows "Membership change unavailable" in a space made with `cf create`. `ui/src/v2/components/access.ts:34` | `cf` | twice | [b21-22](notes/b21-22.md) |
| Nobody can remove or empty an older private row while the group of its readers has a member who came later (36). Ben writes a private note, an owner adds Ada to `children`, and Ben's removal is refused with `policy`, until Ada leaves the group. Cause: the note keeps the readers that it got when it was written. Reading it makes the removal private to them, and the removal has to fit the list, whose readers now include Ada (`admit`, `core/exec/src/runtime/machine/state.rs:1384` and `:1558`). LABEL-47 treats a removal as a write of the list, but the proposed §8.12.5 in `commonfabric/specs` #173, which is open, does not ask for this refusal: for a list that may hide rows, the removal has to fit the readers of the row, here Ben alone. LABEL-131 speaks only of replaced values. The open #11828 adds a check of the row's readers; its description names no repair of this case | the owner takes the new member out, the writer removes the note, and the owner adds the member again. The page of 36 says so | in a browser and repeated with the test of 36; the cause is read | [w3](notes/w3.md) |
| Two people who remove the same thing: one reads "What this action needs does not exist" (28). The refusal comes before the handler runs, so its own message never appears (`moving-boxes`) | none | once each | [v28-30](notes/v28-30.md), [vp9](notes/vp9.md) |
| A handler that reads a private list before it pushes fixes the readers of that moment. Whoever joins the role later cannot open the page, and the next press is refused (`wish-list`) | push without reading, and let the last row of a person count | twice | [wish-list](notes/wish-list.md) |
| `WriteAuthorizedBy` on the list of a role limits handlers and does not stop `cf bind` (`wish-list`) | nothing; an owner can do it | once | [wish-list](notes/wish-list.md) |

### Presence

| Finding | What to do instead | Checked | Note |
| --- | --- | --- | --- |
| A reader sees their own live value, and nobody else gets it. LABEL-106 says so, the guide does not (25) | none | twice | [b23-25](notes/b23-25.md) |
| Live entries cannot be compared with `===`, although LANG-132 gives them an identity | compare `principal` | twice | [b23-25](notes/b23-25.md) |
| A live value with the name from a private profile is refused with "policy" (25) | the name that is stored at joining | once | [b23-25](notes/b23-25.md) |

### Services, models and agents

| Finding | What to do instead | Checked | Note |
| --- | --- | --- | --- |
| `fetchJson` refuses an answer with a field that the type does not declare, also in a nested object, with the error `Decode`. Nothing names the field. `JSON.parse` accepts it, and EFFECT-4 does not decide it. A working pattern can stop when a service adds a field (31) | `fetchText` and `JSON.parse` | twice, also on a server, repeated | [b31-33](notes/b31-33.md) |
| `fetchJson` has no `key`, so "Try again" has no form. `generateText` has one | none | read | [b31-33](notes/b31-33.md) |
| A page cannot stop a run that it started. The request stays `pending`, and a harness that comes later can claim it (35) | the verb refuses while nobody asks | twice | [b34-35](notes/b34-35.md) |
| A run is not told which page asked, so with the usual profile it cannot call the page's verbs (35) | one harness profile for each page | once | [b34-35](notes/b34-35.md) |
| The model gets a handler's refusal as a list of bytes, and the description of a verb is only its name | describe the verb in the prompt | once, and twice | [v34-35](notes/v34-35.md), [b34-35](notes/b34-35.md) |
| `run.pending` is true before anything was asked, so the guide's example says "Working" at once | `asked && run.pending` | twice | [b34-35](notes/b34-35.md) |
| Two people with the same prompt and key get one answer (33) | put the person into the key | twice | [b31-33](notes/b31-33.md) |
| An answer that does not fit gives "The model stopped while the run owed something." | none | once | [v34-35](notes/v34-35.md) |
| A pattern cannot fetch an address on any site that a person types, because a service has one origin (`reading-digest`). It can compute a path on that origin (31) | copy the text | read | [p7](notes/p7.md) |
| A handler with several expressions over a pasted text was refused at 8,000 Chinese characters | cut first | once | [p7](notes/p7.md) |
| A tool from another space is refused with `unsupported` (29) | the same space | once | [v28-30](notes/v28-30.md) |

### Files

| Finding | What to do instead | Checked | Note |
| --- | --- | --- | --- |
| A deployment made with `cf init` refuses every upload with "Upload is not permitted." (21, 22, 39). `max_file_bytes` is 0 there, `core/server/src/directory/files.rs:152`, and 10 MiB with `cf dev`. No document for operators names it | set it in `data/creation.json` | run by two people, and read | [b38-39](notes/b38-39.md), [b21-22](notes/b21-22.md) |
| The type of a file comes from its name, so a handler cannot keep out what is no picture (39) | none | once | [v38-39](notes/v38-39.md) |
| A file event reads the other values of the page when the upload ends, not when the person chose the file. Somebody chooses a photo and turns to the next moment, and the photo goes there (39). If the control leaves the page meanwhile, the upload stops and nothing says so. `client/src/render/files.ts:222` | one control for each moment in a list, with all but one hidden by `display:none` | run with the upload held back, and read | [q3](notes/q3.md) |

### Command line

| Finding | What to do instead | Checked | Note |
| --- | --- | --- | --- |
| A deployment made with `cf init` relays no live values, and nothing says so (25). It needs limits in `CF_PRESENCE` and the feature in `CF_OFFERS`, which replaces the whole list | set both | once | [b23-25](notes/b23-25.md) |
| `cf instantiate --bindings` wants the numbers of fields and says `Expected a number or integer binding` (20, 30, 37) | the numbers from the lock | once each | [v36-37](notes/v36-37.md), [v19-20](notes/v19-20.md), [b28-30](notes/b28-30.md) |
| An instance without a value for its role list is refused as `invalid`, also with a default (36) | `{"children":[]}` | once | [v36-37](notes/v36-37.md) |
| The refusal of a version that admits more readers names a number and not the field | look in the lock | twice | [b36-37](notes/b36-37.md) |
| `position` in the receipt of `cf call` is not the number that `cf recover` and `cf branch` take. After one event it said 30, and `cf history` 33. With the first number, the space went back too far and a row was lost. The open #11164 removes the number from the receipt | take the number of `cf history` | once | [vp10](notes/vp10.md) |
| `cf call` takes a tagged union only with the number of its member, `{"role":{"1":{"kind":"partner","of":16}}}`. The message shows the whole type and not this form | the number | once | [q4](notes/q4.md) |

### Documentation

What the documents should add is in the [list
below](#what-the-documentation-should-say). These statements are wrong or
disagree with each other:

| Statement | What holds | Checked | Note |
| --- | --- | --- | --- |
| "Choose the lifetime and the readers" shows `Wish<{ name: string }, "home", "profile">` | It never shows a profile. The type needs `InstanceRef` and the fields of Home | once | [b21-22](notes/b21-22.md) |
| The same section: "The rest of the instance works as usual" for an empty role | Finding 7 | twice, repeated | [v36-37](notes/v36-37.md) |
| "Let a button start an agent": a run "can change something only if the person told it to" | The README of `cf-harness` and its tests say that it can change rows | read | [b34-35](notes/b34-35.md) |
| "Move a row by dragging it": a person can drop any row that the page shows | Not a row from `find` | twice | [b14-15](notes/b14-15.md) |
| "An event can create several instances, also in a loop" | Not in `cf test` | twice, repeated | [b28-30](notes/b28-30.md) |
| "Read another instance's rows" and "Read another instance's query" on `isUnavailable` | Only the second is right for a query | twice | [b28-30](notes/b28-30.md) |
| "Show each reader the rows they may read" calls its rule "proposed" | It holds today | once | [b36-37](notes/b36-37.md) |
| The README of the language: check membership before editing | A removed row is refused anyway, before the handler runs. Two events at the same moment were not tried | three times for a removed row | [b05-07](notes/b05-07.md), [vp9](notes/vp9.md) |
| LANG-52, LANG-56, LANG-58, LANG-93 and LANG-111 | The compiler refuses what they allow | twice | [b16-18](notes/b16-18.md), [b26-27](notes/b26-27.md) |
| One paragraph stands twice in "Send an event for each row" | | read | [v34-35](notes/v34-35.md) |

## Security and privacy

"Owner", "writer" and "reader" are roles in a space. Nothing here was tried
against a server that others use.

### Somebody can read or change what a pattern promises to protect

1. **An ordinary press can publish a private text.** A person's text in
   `PerUser<Confidential<…, User of CurrentPrincipal>>` reaches everybody if the
   page passes it as the argument of a press, `onClick={() => share(s)({ text:
   s.draft })}`, and the handler stores `text` in a public field. The same
   handler is refused with `policy` if it reads `s.draft` itself. Nothing on the
   page has to say what the button does. Who can do it: whoever writes the
   pattern, when the person presses. *Run for this report*, with two sources in
   `cf test`, also at commit 831a237e45: another person then read the text.
   [Plan 3 of the runtime layers](../../../plans/runtime-layers/03-arguments-and-press.md)
   already lists the cause: an event carries no labels to the server.
2. **The maker of an instance, and an owner, can give themselves the role that
   protects a value.** A field `Confidential<…, readonly [UserRole<"to">]>` can
   be read by whoever is in `to` now.
   - An owner of the space can change `to` with `cf bind`, or save a version
     with a handler that writes `s.to = issuer`. In 24 the owner then read who
     gives to whom, and the giver no longer could. Both were run with `cf read`
     as three people, twice.
   - A writer whose event created the instance can use `cf bind` as well. In
     `message-in-a-bottle` the sender read their own letter again, and the
     recipient got `not-found`. Run once. In 24 an owner who had drawn the names
     and was made a writer later could still do it. In a form of `flat-hunt`
     with an instance for each flat, the writer who had saved the flat opened
     its ratings in this way before everybody had rated. Run once. The pattern
     now keeps the ratings in a list that no output and no view reads, and there
     `cf bind` is refused to that writer and to an owner.
   - Other writers and the recipient are refused (`role`).
   - It matters whether the field of the event names readers. If it does, an
     owner who is not among them reads nothing. If it is a plain `{ text: string
     }`, the owner reads the old letter. Run twice.
   - If the old value is bound again, no page shows that it happened.
3. **A new version can send the next private text elsewhere.** `cf save` refuses
   a version that gives a stored private list more readers. It accepts one that
   removes the readers from the field of the event that fills the list. The next
   text then went to a public list, without a notice. Rows from before stay
   protected. A list without a label has no such protection: in `flat-hunt` an
   owner can save a version that shows the closed ratings, and nothing tells the
   others. Run twice. A writer cannot. On a branch nothing shows it even
   afterwards: the owner made a branch with `cf branch`, saved a version with
   one more output there, and read all closed ratings with `cf --branch <number>
   read`. The main line had no such output. Run once; a writer got `role` for
   the branch and `not-found` for the version. In the same way, an owner could
   change the text of the reviewed button "Approve" in 37 to "Say hello", and a
   press still made a purchase. Run once.
4. **`cf undo` takes back what a pattern calls final.** In `message-in-a-bottle`
   the sender, or an owner with `--sender`, can undo the event that put in a
   letter, and the recipient then reads an empty text. In `house-rules` a yes
   can be given only by a press, and undoing its withdrawal brings it back
   without one. An owner can do this for somebody else. In 24 an owner can undo
   "Put all names back in the hat". In `quiz-night` the last answer opens all
   answers: the player read them, undid that event, answered again and got the
   point. Run once each. An owner can also take the whole space back with `cf
   recover` after reading what it had opened. If `once` sends the opening as an
   event of its own, as in `flat-hunt`, an undo of the last answer leaves it
   open. That event needs `RequiresOwner`, or a friend can send it and undo it.

   A rule "whoever is A cannot become B" does not hold either. In `wish-list` a
   writer undid the event "It is my birthday", became a guest and read who gives
   what. The pattern now lets a guest admit each further guest. An owner still
   gets in: they undid the first guest's event with `cf undo --sender`, and were
   the first guest themselves. Run once each, on a server.
5. **Any member can read a row of a list that no page shows, if they have its
   address.** `flat-hunt` keeps its closed ratings in a list without a label,
   which no output, no view and no handler behind a button reads. `cf read
   <instance>/sealed` answers `not-found` to everybody. But `cf session` with
   `resolve` and then `read_row` for the address of Ben's rating gave the whole
   row, with the stars, to a writer, to a reader and to the owner. Without the
   `resolve` it answers `not-found`, and somebody without access to the space
   got nothing. Run once, on a server.
   - What limits it: the address has 27 bytes that nobody can guess. It is in
     the receipt that Ben gets. It was searched for, and not found, in the
     messages to the browsers of the owner, a writer and a reader while Ben
     rated, and in `cf history`. So the ratings stayed closed.
   - Only a label refuses such a read. The open #11820 applies the rules of a
     list to this kind of read. By its description it concerns lists that state
     their readers, so it does not change this case. It was not tried.
6. **An instance stays readable after its row is gone.** Removing the row with
   the `InstanceRef` leaves the instance and its rights. The person on the tag
   of a bottle still read a letter that had been taken out, and in 24 old
   envelopes still gave their names to their givers. No way for a handler to
   delete an instance was found. The patterns now empty the other instance. Run
   once for each.
7. **A refused export shows that a private row exists.** For a list with
   `AllowListingSkip`, `cf read` of the export, or of `[UI]`, returns an empty
   list until somebody writes the first private row, and `not-found` afterwards.
   Whoever can read the page learns that it happened, and when. Run once (36).
8. **Somebody who has left a group keeps reading** rows whose readers are "the
   writer or the group", because the group is fixed when the row is written. The
   guide names this fault, SIDE-323. Run in 36.
9. **A run that the page has stopped can still act.** A harness that came later
   claimed it, and its call was accepted because the page was waiting for
   another run (35). Run twice.
10. **One writer can close a page for everybody.** A stored number of `1.6e-8`
    did it in `quiz-night`, where each player can enter a number. So does any
    list or text that takes the page over the limit of the server (finding 6).
    For a time zone that does not exist, [v40](notes/v40.md) reports the same,
    run on a server with 40. It could not be repeated in `cf test`: in thirteen
    small sources, and in a copy of `medicines` without its check, the page
    stayed open.
11. **Somebody can appear under another name in 25.** The page sends the name
    that stands beside a live value, for the reason in finding 17. Whoever calls
    the handler from a page of their own can send another name. The handler
    stores it beside the true account, but the page shows only the name. Read.

### Seen once, and not explained

In `wish-list`, text that was read from the browser of the person who wishes had
the line "Cleo and Ada can see who gives what. Ben cannot." The page computes it
on the server, for guests only. Either the server sent a guest's view to the
wrong session, or the text came from another browser window. Neither could be
shown:

- One agent read the source of the server, the client and `agent-browser`, and
  found no way for it to happen.
- Another one opened the page again with the same version of the pattern: about
  15,200 times with a program that reads the first answer, and about 1,500 times
  in a browser. No answer had a guest's text. Of these, only nine repeated the
  exact state of that moment.

The recording of the moment was not kept. Whoever sees such a thing again should
save the frames of the browser's WebSocket
([wish-list](notes/wish-list.md)).

### What a pattern can give away without an error

- **That something private has changed.** Each answer of `cf read` has the
  `position` of the space, which grows with each event. Whoever finds a public
  list unchanged and the number higher knows that somebody did something, and
  not what. Run (`wish-list`).
- **A label that is missing.** `cf test` cannot state that somebody may not read
  a list: all tests of `wish-list` passed without its label, because the page
  had a condition too. `peek.fixture.tsx` there is a second pattern that shows
  it. Run.
- **The order of public rows.** If 24 adds them in the order of the draw, the
  next row is the answer. No label covers the order of a loop. Run.
- **Starting rows** can be read by every reader of the space, and their list
  cannot be private. Run (`medicines`).
- **`cf-map`** requests its pictures from `tile.openstreetmap.org`, so that
  server learns which places a private page shows. No property prevents it.
  Read, `ui/src/v2/components/cf-map/map-layer.ts:149`. The remedy is in [plan
  14 of the runtime layers](../../../plans/runtime-layers/14-what-leaves-the-page.md).
- **The type of an uploaded file** comes from its name. A text named `fake.png`
  passed a check for pictures. Run (39).
- **Text from a model or a receipt can imitate the page** on which a person
  approves it: an item with line breaks looks like another total. Read. 33
  therefore puts each name on one line.

### What was tried and held

- Only the giver's browser received the name in 24. With another name, the bytes
  that the others received were the same.
- The answers of `quiz-night` were refused to the owner, to a writer and to
  their author while the role was empty, also through a branch and the history.
  The recorded messages to the browsers did not contain them.
- In `flat-hunt` only the browser of the person who gave a rating received it
  before the ratings opened, also while somebody else rated.
- A reviewed press stored nothing when the disclosed price or words changed
  while the mouse button was down, or while the press waited offline (37,
  `house-rules`).
- A script, `onerror`, an `iframe` and a `javascript:` link in a text for
  `cf-markdown` did nothing (16, 17).
- A handler that reads a confidential value cannot change a public list or a
  public field (but see entry 1 for an argument).

Two open pull requests close gaps that the notes did not find: #11820 another
way to read a row against the rules of its list, and #11828 a handler in which a
private value decides that the row of somebody else changes.

## What the documentation should say

Each line can be done by itself. Messages and their remedies are already in
[REFUSALS.md](../../../../patterns/examples/learn/REFUSALS.md), which the guide
could link from its start.

### `docs/common/patterns/compiled.md`

| Section | What to add |
| --- | --- |
| The whole guide | A first part with what a first pattern needs. It has about 3,500 lines |
| Write the entry | Which constants work at the top of a file |
| Write the entry | The sources that `.map()` takes in a view, and the three ways around the limit (finding 5) |
| Write the entry | A list inside a list, with the table of [nest](notes/nest.md) (finding 3) |
| Write the entry | `interface` for rows, `type` for records, events and inputs of helpers (finding 11) |
| Write the entry | The message of a `throw` is a literal |
| Write the entry | Starting rows: what the row type excludes, negative numbers, no import from the file, no `once` or `agent` |
| Write the entry | A tick sends the new value, a counter sends the step, and a press that counts once sends a number that the page showed (finding 20) |
| New: Buttons in a list | The four ways to keep the second press of a double click away from the next row (finding 4) |
| Write the entry | The third parameter of a handler: `time`, `utcDay`, `random`, `issuer` |
| Write the entry | What is refused before a handler runs: an unknown name of a union, a missing or unknown argument, `NaN`, and an event of more than 65,536 bytes. What the handler has to check: a fraction, 0, a negative number, `1e300`, and a text of 60,000 ASCII characters ([q4](notes/q4.md)) |
| Write the entry | The arrow of an event holds one call. `push` takes no spread. A function that adds rows stands in the handler |
| Write the entry | A function that changes the state takes `PatternState<State>` |
| Write the entry | `<main>` is already on the page of the host |
| New: Forms | One form with two fields and `<button type="submit">`, Enter, a field for a number that can be absent, what a field shows after a refusal |
| New: Forms | The handler that stores reads the stored fields, and a second one on `onSubmit` empties them (finding 1), with its three traps. `cf-message-input` where one text is enough. Change "Submit a guarded draft" and "Two presses before the first answer", which recommend one handler |
| New: Forms | A `select` that stores a union, with options written out, and one that works as a menu |
| New: Dates, or "Read and compute with dates" | The date field that ignores `""` and early years. `utcDay` east and west of Greenwich. A day that begins at four. Which of two equal times counts |
| New: How much work a page may do | The general rule of [size-06-20](notes/size-06-20.md), with its six steps, the three rules of [size-21-40](notes/size-21-40.md), the two limits of the server, the costs of common calls, `Map` and `Set`, and a copy with the rows of two years that is opened in a browser |
| New: People | `issuer`, `viewer`, `principalOf`, a wish for a profile that works, and that a private profile is normal |
| New: `Text` | Declare it, bind the editor, read and change it, `profiles`, and that `push` takes no text for it |
| New: Files | `cf-file` in both forms, its event, which reads the page after the upload, `img` and `audio`, `file.type` comes from the name, the size limit, `mockFile()` |
| New: Ask a service or a model | One request with its three states, `undefined` sends nothing, the options, which types are accepted, the keys |
| New: Ask a service or a model | One request after another with `once`, undeclared fields, text that imitates the page |
| New: Store which pattern to show | `PatternRef` and `bind` with an example, and what cannot be bound |
| Write a loop, Take a text apart | `\p{L}`, a `Set` in a loop, `match` costs the whole text, cut before searching |
| Work with local arrays and records | Computed differences are rounded before they are compared. No early `return` in a callback, no `Map` as a result, no change of a local record |
| Create an instance in a handler | The pattern needs a name. The instance stays when its row is removed |
| Read another instance's rows | `isUnavailable` is for fields, `myRole` for queries. A removed instance looks like a closed one |
| Choose the lifetime and the readers | Repair the example of a profile. That a press which saves a `PerSession<Confidential<…>>` draft, which the section recommends, is refused if the handler also writes a field that is no list ([choir](notes/choir.md)) |
| Choose the lifetime and the readers | A value for a role belongs in an instance of its own (finding 7) |
| Show each reader the rows they may read | That a new member of the group of readers blocks the removal of older rows, until the runtime permits it ([w3](notes/w3.md)) |
| New: Keep a value closed until a condition holds | The list that nobody is shown, as in `flat-hunt`, when a label is better, and `once` for the opening, so that an undo does not close it again ([flat](notes/flat.md)) |
| Choose the lifetime and the readers | What `Confidential` does not promise: owners and makers, updates, branches, undo, order, number and time. That a list which is not exported is hidden by its addresses only, and that only a label refuses |
| Choose the lifetime and the readers | Label the field of the event, and why |
| Choose the lifetime and the readers | A public flag beside a private text refuses the event |
| Choose the lifetime and the readers | What a reader sees after a press that changes shared data |
| Choose the lifetime and the readers | A list with a label: a `slice` that goes to a function reads the whole list, which ends at 4,096 rows |
| Choose the lifetime and the readers, `Presence` | The settings of the deployment, a reader publishes nothing, and the faults of finding 17 until they are repaired |
| Choose the lifetime and the readers, parts | Who draws the parts, and how to find out |
| Search text | `spans`, `score`, `prefix`, `weights`, `match`, how to mark the words that were found, and that the query is an input |
| Review a saved copy | The three attributes under a condition, a computed text in `discloses`, `white-space` in a `cf-button`, that undo needs no press, and that an approved row stays in its place (finding 4) |
| Let a button start an agent | `asked && run.pending`, the profile of the harness, that a run without a command can change rows, that a second press is refused |
| Show a pending action | Which handlers run in the browser at once, and that `time` and `utcDay` from the third parameter end this (finding 1). The elements that may stand around the text |
| Move a row by dragging it | Rows from `find`, `type` is shown, `user-select`, the order of the two events |
| Vector graphics | No `style`, the accepted attributes, no empty `d`, turning in place of `Math.sin` |
| Show a destination | An example with a form and a button |
| Install and upgrade | What an update can and cannot change, and that moving a handler needs a rename |
| Write the entry, lists in a view | No index. `s.days.indexOf(day) + 1` works |
| A list of what is missing | `localeCompare`, `encodeURIComponent`, `toLocaleString`, `Math.PI` and `Math.sin`, each with its replacement |
| Send an event for each row | Remove the paragraph that stands twice |

### Other documents

| Document and section | What to add |
| --- | --- |
| `docs/common/patterns/style.md`, Smallest Button Retheme | Where the object goes, because a constant at the top of a file is refused |
| `docs/common/patterns/style.md`, Refused declarations | The list of accepted properties |
| `docs/common/patterns/style.md`, new section on the page | `width:100%`, `minmax(0, 1fr)`, `overflow-wrap`, the bar of the shell |
| `docs/common/components/COMPONENTS.md` | `cf-keybind`, `cf-markdown` and its HTML, the pictures of `cf-avatar`, `cf-map` and its outside server, blank texts in `cf-message-input`, `onChange` of `cf-input`, and which components work with a native form |
| `docs/development/pattern-tests.md`, Write a test | What a predicate takes. That a test file holds only tests |
| `docs/development/pattern-tests.md`, Write a test | `.refused` after `presses` and not after `fills` |
| `docs/development/pattern-tests.md`, Write a test | How to press a form, a `cf-message-input`, a `cf-checkbox` and a submit button |
| `docs/development/pattern-tests.md`, Write a test | The clock starts on November 14, 2023, at 22:13:20 UTC |
| `docs/development/pattern-tests.md`, Write a test | The names of errors for `mock` |
| `docs/development/pattern-tests.md`, new section on limits | Everything in the table of finding 10, that `Limit` is a limit of `cf test` and not of the server, and the order of role and handler |
| `docs/development/cf.md`, Start a local deployment, Configure services | `max_file_bytes` and three more limits, `CF_PRESENCE` and `CF_OFFERS` after `cf init` |
| `docs/development/cf.md`, Connect and save a pattern | An example of `--rename` after a handler has moved |
| `docs/development/cf.md`, Read and call | `--bindings` with the numbers of fields, role lists, and a tagged union in `cf call` |
| `docs/development/cf.md`, History | What an undo and `cf recover` take back, that the keys of `once` stay used, and that `cf recover` and `cf branch` take the number of `cf history` |
| `docs/development/CONFIGURATION.md` | `CF_PRESENCE` and `CF_OFFERS` |
| `docs/development/runtime-layers.md`, statement 5 | That a release by a press is not built |
| `base/pattern-language/README.md`, Row references | When the check of membership matters |
| `docs/specs/compiled-row-runtime/02-pattern-language.md` | LANG-52, LANG-56, LANG-58, LANG-93, LANG-111 and the example before LANG-86 against the compiler |
| `docs/specs/compiled-row-runtime/10-effects-and-agents.md` | Whether `fetchJson` allows undeclared fields |
| `patterns/examples/cf-code-editor-cell` | Leave out `role="textbox"` |

[f1]: #1-a-form-stores-joined-or-cut-off-text-after-quick-typing

[f2]: #2-after-a-page-reads-a-private-value-its-public-values-count-as-private

[f3]: #3-a-list-inside-a-list-cannot-use-the-row-around-it

[f4]: #4-the-second-press-of-a-double-click-reaches-another-control

[f10]:
#10-cf-test-passes-what-fails-in-a-browser-and-refuses-what-a-server-opens
