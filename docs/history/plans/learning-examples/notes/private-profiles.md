---
status: historical
created: 2027-01-01
archived: 2027-01-02
reason: "Notes that an author or a tester took while the learning examples were built."
---

# Notes on pages for a person with a private profile

### After a page has read a private value, its own public values count as private

Kind: bug. Severity: blocks. Checked: run for what happens, read only for the code.

One cause explains three notes: "A person with a private profile cannot open some
pages" in `v21-22.md`, "A component property refuses a value that only some people
may read" in `v28-30.md`, and the refusals of 37 and 38. The smallest source:

```text
interface State { profile?: Wish<InstanceRef<ProfileView>, "home", "profile"> }
export default pattern((s: PatternState<State>) => {
  const p = s.profile;
  const name = isUnavailable(p) || p === undefined ||
      isUnavailable(p.profile) || p.profile === undefined
    ? ""
    : p.profile.displayName;
  return {
    [UI]: (
      <main>
        <p>{name}</p>
        <cf-input aria-label={myRole() === "owner" ? "a" : "b"} />
      </main>
    ),
  };
});
```

With a private profile, `cf read …/%5BUI%5D` gives its owner
`{"class":"not-found","status":"refused"}`. The label does not depend on the
profile, and this person may read both values.

What happens, in three steps (paths in `runtime/core/`):

1. `name` is computed with a condition on the profile. From there on, each value
   that the same function computes has the limits of the profile (LABEL-29 and
   LABEL-30). A page is one function, and an item of a list is another.
2. A property of a `cf-` component and an input of a guest frame take public data
   only. The check is the ceiling `labels.public()` at the end of `sink_at`,
   `exec/src/cfc/sinks.rs:197`. Exempt are the properties in `DRAWN`,
   `verify/src/plan/viewer.rs`, such as `disabled` and `placeholder`.
   `aria-label` and `aria-pressed` are not in that list. Native elements are
   exempt too.
3. `Frame::project` refuses the whole page for such a value,
   `exec/src/subs/mod.rs:623-627`. It would leave only the property empty if
   `Target::public_property` held. `selected_by`
   (`exec/src/render/targets.rs:138-143`) turns that off, because it takes the
   limits of the whole row of the page, and after step 1 these include the
   profile.

The compiler tries to prevent this. It computes such properties first if all that
they read is "public by its declaration" (PLAN-40). `declared_public`,
`compiler/src/lower/view/first.rs:20-35`, does not count as such:

- an optional reference to a row (`chosen?: Film`), line 28: 38 and the note in
  `v21-22.md`,
- `myRole()`, which is a dynamic read, line 31: 37,
- a value from another instance or through another row, line 32: the list in
  `v28-30.md`, and `` `Remove ${entry.piece.title}` `` in 38.

So not every property in such a list item is refused. `aria-label={row.title}`
beside a private name works if `title` is a field of the row itself and no condition
around the component reads one of the three. In 39 the condition
`photo.by.principal === viewer` around the "Remove" button was enough.

The refusal does not need a profile. `cf test` shows it with a private field of the
page itself, `note: PerUser<Confidential<Default<string, "">, Mine>>`, in the place of
the name: `display refused: Refused`. `../FINDINGS.md` has the source. The refused
press below did not appear in `cf test` with such a field.

The expressions: in 37 `aria-label={isParent ? "Where it comes from" : "What you
would like"}` on a `cf-input`, which is on the page only after joining. In 38
`tempo={tempo}` and `beats={beats}` of the guest frame, which both depend on
`s.chosen`.

Does a stated rule require the refusal?

- For a component property, no. CLIENT-62 says that a private value "leaves only
  that property empty" if the presence of the component is public, and refuses only
  if "a private condition or list decides whether the component appears". In the
  source above nothing decides that. `aria-label={name}` on a `cf-button` without a
  condition is refused as well. The code is stricter than its specification.
- For a guest frame, CLIENT-62 asks for the refusal if the value is private. The
  tempo is private only through step 1.
- `runtime-layers.md` asks for the opposite: a value is withheld by itself
  (statement 3), and "not found" is not for something that the person may see
  (statement 11). `plans/runtime-layers/03-arguments-and-press.md` lists the rule
  "public data only" among four that compensate for lost labels. Its changes 5 and 7
  remove it.

Instead: the controls for joining are a pattern of their own, `learn/join.tsx`. Only
this part reads the profile, so nothing else on the page gets its limits. This made
37 and 38 open without another change. In a list item that shows names, 38 and 39
compute the label of the "Remove" button before the names. A value that is computed
before the private one stays public, and the order of elements in the view does not
count.

### A press that stores a fixed value in a tab field is refused

Kind: bug. Severity: blocks. Checked: run for what happens, read only for the code.

Same cause, and the page opens. In the source above, with `n: PerSession<number |
undefined>`:

```text
const set = handler<{ to: number }, State>(({ to }, s) => { s.n = to; });
…
<button type="button" onClick={() => set(s)({ to: 3 })}>x</button>
```

The person with the private profile reads "This action is not allowed by the
space’s policy." The compiler makes `3` a column of the page (`EventArgument::Column`,
`compiler/src/lower/view.rs:823`), so it has the limits of the profile. The browser
runs a handler that writes a tab field itself, with these limits, and `n` does not
admit them (`exec/src/runtime/machine/state.rs:1384`). The same press works if the
handler writes a shared field, because the event carries no labels to the server.
Statement 3 says "A field that declares no readers stores a value whatever limits it
has". In 38, "Faster" and "Slower" did not work for this reason, in a version that
opened.

Instead: the same part `Join`.

### A text control and a slider show nothing, or a wrong value

Kind: surprise. Severity: costs time. Checked: run.

In a version of 38 that read the profile on the page, the slider
`` value={`${tempo}`} `` stood at 135 for the person with a private profile while the
page said 72. CLIENT-62 says that a text control stays blank for a value that
not everybody may read. A range input has no blank state, so it shows its middle.
Nothing tells the person or the author.

### A profile that becomes private later

Kind: surprise. Severity: costs time. Checked: run.

Somebody who joined with a public profile and then makes it private reads their own
name through the list of people. Every list item that shows it then has the
limits above, for this one person. 38 did not open, and a moment of 39 with their
photo did not open and gave no message. An author who tries a page only with a person
who joined under a typed name does not see this.

### `cf test` does not draw a part, and a part cannot be tested alone

Kind: missing feature. Severity: costs time. Checked: run.

With the join controls in a part, `field("Your name")` gives "the part `Join` has one,
and `cf test` does not draw the parts of a page". The message is good. A test that
applies `Join` itself to the exports of 21 fails with "handler and pattern disagree
about policies or scope for people", which names `people.ts` and not the reason.
So no test covers the join controls. The tests of 36 and 37 send `join` instead.

### One name in a computed list makes the whole record private

Kind: surprise. Severity: blocks. Checked: run.

21, 22 and the tool library computed a list at the start of the page and used it in
the view:

```text
const films = s.films.map((film) => ({
  film,
  mine: …,                                  // public
  voters: s.people.filter(…).map((p) => nameOf(p)).join(", "),
}));
… {films.map((f) => <cf-button aria-pressed={f.mine}>…</cf-button>)}
```

If Ben voted, and then made his profile private, 22 did not open for him any more,
and the same happened in the tool library when he had borrowed something. In 22 it
did not help to compute `voters` as the last field, also not together with labels
that the view computes first. What works is both of these, and the first one alone
is not enough:

- The list holds the persons and not their names (`voters: s.people.filter(…)`).
- The view computes the labels of the buttons before it calls `nameOf`.

Without an event that puts a name into the list, 22 opened. So an author has to
act first, then make the profile private, and then open the page again.

### The state of the examples

Checked: run, on 2027-01-01 and 2027-01-02, with Ben as a writer and Ada as the
owner. Both joined under typed names with private profiles, published them, took
the names from the profiles, and made them private again.

Before the repairs, 21 did not open for Ada, an owner with a private profile, because
of the chores that only an owner can change, and 21, 22 and the tool library did not
open after the last step. After the repairs, 21 to 26, 28, 30, 36 to 39, potluck and
the tool library use `Join`, and passed all steps, also the last one. 27 and 29 show
no names. 28 and 30 no longer keep a profile in their own rows, so a name appears only
once the person has joined.
