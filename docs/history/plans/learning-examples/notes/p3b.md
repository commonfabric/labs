---
status: historical
created: 2027-01-01
archived: 2027-01-02
reason: "Notes that an author or a tester took while the learning examples were built."
---

# Notes from garden-year and car-care (practice, level 3)

### A union of three cases is not narrowed after `return` and `||`

Kind: missing feature. Severity: costs time. Checked: run.

```text
type Typed = { kind: "amount"; km: number } | { kind: "problem" } | { kind: "nothing" };
…
const typed = read(value);
if (typed.kind === "nothing") return;
if (typed.kind === "problem" || typed.km === 0) throw new Error("No.");
s.km = typed.km;
```

TypeScript accepts the last line. The compiler refuses it with `unknown field km`,
which reads like a misspelled name. With a union of only two cases and without the
first `if`, the same lines compile. `car-care` writes
`if (typed.kind !== "amount" || typed.km === 0)`, which works.

Confirmed by a second run.

### A field for a number that can be absent needs a check for `undefined`

Kind: documentation. Severity: small. Checked: run.

`<input value={String(s.n ?? "")} />` with `n?: number` gives
`invalid scalar conversion`. The next attempt, `` value={`${s.n ?? ""}`} ``, gives
`` Incompatible values. Expected `string`, but received `number` ``. Neither
message says what to write. This works, also directly in the attribute:
`value={s.n === undefined ? "" : String(s.n)}`. `car-care` has it as a function at
module scope, because it needs it more than once.

Confirmed by a second run.

### `aria-expanded` works on a `button` and not on a `cf-button`

Kind: missing feature. Severity: small. Checked: run.

`<cf-button aria-expanded={s.open}>x</cf-button>` gives
`invalid attribute aria-expanded`, and a native `button` takes it, as in
`garden-year`. A `cf-button` that opens a part of the page can therefore not tell
a screen reader whether it is open. `car-care` uses `aria-pressed`.

Confirmed by a second run.
