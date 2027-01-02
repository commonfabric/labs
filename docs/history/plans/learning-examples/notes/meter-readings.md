---
status: historical
created: 2027-01-02
archived: 2027-01-02
reason: "Notes that an author or a tester took while the learning examples were built."
---

# Notes from writing the practice pattern meter-readings

### An `import type` in the other direction is a `cyclic import`

Kind: gap in the documentation. Severity: small, costs one run. Checked: run with
`cf test`, seen twice: in the first compile of this pattern and in the source below.

```text
// main.tsx
import { label } from "./label.ts";
export type Kind = "gas" | "water";
// … a pattern that calls label(s.kind)

// label.ts
import type { Kind } from "./main.tsx";
export function label(kind: Kind): string {
  return kind === "gas" ? "Gas" : "Water";
}
```

Expected: TypeScript drops an `import type`, so the two files do not need each
other when they run, and `deno check` accepts them. Happened:
`label.ts:1:27 cyclic import`. The message names one of the two files and the place
of the path, and not the way around. Neither REFUSALS.md nor compiled.md has the
message. Done instead: the types are in a file that imports nothing from the others.

### Memory, and not work, limits a page that computes over all readings

Kind: surprise. Severity: small. Checked: run in Chrome, one fill for each number.

The page goes through all readings about ten times: three tabs, a chart, a
comparison and an estimate. It opened with 75, 315, 780, 1,095 and 2,100 readings,
and was refused with 3,300, 4,800 and 7,200, each time with
`reached the limit “value-bytes” (33554432)`. The limit for work, `fuel`, did not
come first. The pattern takes 500 readings for each of its three meters.
