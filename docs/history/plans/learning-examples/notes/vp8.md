---
status: historical
created: 2027-01-02
archived: 2027-01-02
reason: "Notes that an author or a tester took while the learning examples were built."
---

# Notes from verifying the practice patterns of level 8 (house-rules, message-in-a-bottle)

### The writer of a letter can read it again with `cf bind`

Kind: documentation, and an open security question. Severity: blocks a promise. Checked: run.

`b23-25.md` has this for an owner. It holds for a writer too, if a handler created
the instance on their event. Ben, a writer, had put a letter to Cleo into a bottle
with `text: Confidential<Default<string, "">, readonly [UserRole<"to">]>`:

```text
cf bind <space> <bottle> <id of the input Bottle.to> "<did of Ben>"
```

It commits. Then `cf read <bottle>/text` gives Ben the letter, and Cleo gets
`not-found`. Ben can bind Cleo again, and nothing on a page shows that it happened.
The event names Ben as a reader, because its sender has to be one. The role was the
only thing that withheld the letter.

An owner who was not the sender reads nothing in this way, and Cleo cannot bind
(`role`). `text` and `corked` cannot be bound (`invalid`). The comment in
message-in-a-bottle said that the writer is refused. It now names this.

### `cf undo` takes back what a pattern calls final

Kind: documentation. Severity: blocks a promise. Checked: run.

- Message in a bottle: "Nobody can take a letter back once it floats." Its writer
  can undo the event that put the letter in. An owner can too, with `--sender`. The
  person on the tag then reads an empty text, and the writer can put in another one.
- House rules: a yes needs a press, and `cf call` is refused with `evidence`. A yes
  that was taken back returns without a press when the event `takeBack` is undone,
  by a program of that person or by an owner with `--sender`. An owner could undo
  `moveOut` too, and the yeses of that person counted again.

The sections of `compiled.md` about `TrustedActionWrite` and `Confidential` do not
mention undo. An author who writes "only a press can do this" has to know it.
Nothing was changed in the patterns. Their comments say it now.

### An instance stays when the row that points to it is removed

Kind: documentation. Severity: blocks a promise. Checked: run.

"Take the letter out again" removed the row with the `InstanceRef` to the bottle:

```text
s.finds.remove(find);
```

The bottle stayed in the space with the letter in it. Cleo, the person on the tag,
still read it with `cf read <bottle>/text`. She could have the address from the
list, which everybody can read. So a handler that takes something back has to empty
the other instance as well. `bottle.tsx` now has `uncork`, and the button calls
it. I did not find a way for a handler to delete an instance, and `compiled.md`
does not say at `InstanceRef` that the instance stays. "Put all names back in the
hat" in 24 removes its rows in the same way. I did not try that one.

### A press is refused after an owner has changed a role, and a call is not

Kind: surprise. Severity: small. Checked: run. I do not know the cause.

Ben writes a letter to Cleo, and the owner Ada binds `to` to Ada before the cork is
in. With `cf call <bottle>/cork` Ben's letter goes to Ada. In the browser the
press is refused with "This action is not allowed by the space’s policy.", also
after a reload, and also if the letter was typed after the change. The same happened
with a letter to Ada and a change to Cleo. After Ada had bound Cleo again, the press
worked. This is good for the writer, but the message does not say that the tag has
changed.

### A handler cannot look at a confidential value and then change a public list

Kind: documentation. Severity: small. Checked: run.

`if (find.bottle.corked) throw new Error("…")` before `s.finds.remove(find)` makes
each event `policy`, also if the value is `false`. It is right, since the list would
tell something about the value, and it is the same rule as in "Setting a public
flag" in `p8.md`. The check can only be in the view.

### A second list of the same rows makes its rows read-only

Kind: documentation. Severity: costs time. Checked: run.

With `finds: Default<Find[], []>` and also `opened: PerUser<Default<Find[], []>>`,
a handler that had compiled before is refused at `find.afloat = true`:

```text
A record cannot be changed. Assign a new one, such as `{ ...record, field: value }`, to a `let`.
```

The message names neither the new list nor the reason. A field on the row does what
I wanted: `opened: PerUser<Default<boolean, false>>` in `Find`.

### `cf test` takes a person as an input and not in an event

Kind: missing feature. Severity: small. Checked: run.

`Bottle({ from: ada, to: ben })` works. `ada.sends(bottle.cork, { text: "a", to: ben
})` gives "unsupported or ill-typed pure test expression". `({ read }) => ({ to:
read(bottle.to) })` works.
