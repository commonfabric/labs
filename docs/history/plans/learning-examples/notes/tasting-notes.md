---
status: historical
created: 2027-01-02
archived: 2027-01-02
reason: "Notes that an author or a tester took while the learning examples were built."
---

# Notes from the practice pattern tasting-notes

### A record cannot have a default

Kind: gap. Severity: costs time. Checked: run, in two patterns.

```text
type Size = { wide: number };
interface State { size: Default<Size, { wide: 2 }> }
```

`cf test` refuses this with ``write a literal default or `[]` ``, and
`deno check` accepts it. `PerSession<Default<Size, { wide: 2 }>>` gives the same
message. The cause is in `runtime/core/compiler/src/types/annotations.rs`: apart
from the starting rows of a list, a default is a text, a number, a flag or
`null`. What works is an optional field, `size?: Size`, which is read as
`s.size ?? { wide: 2 }`. `REFUSALS.md` does not have the message.
