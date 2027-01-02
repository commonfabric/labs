---
status: historical
created: 2027-01-01
archived: 2027-01-02
reason: "Notes that an author or a tester took while the learning examples were built."
---

# Notes from the pilot (01)

### A theme object in a module constant is refused

Kind: documentation. Severity: costs time. Checked: run.

`docs/common/patterns/style.md`, "Smallest Button Retheme", shows
`const buttonTheme = { … }` followed by `<cf-theme theme={buttonTheme}>`. A new
author puts that constant at module scope. The compiler then says:

```text
main.tsx:71:24 cannot capture `tint` here because it is not a scalar literal.
You can compute it inside the callback, read it from state in a `map` or
`filter`, or bind a constant scalar. A comparator reads only its two arguments.
```

Smallest source:

```text
const tint = { accentColor: { light: "#2a7fb8", dark: "#7cc4ee" } };
export default pattern((s: PatternState<State>) => ({
  [UI]: <cf-theme theme={tint}><p>{s.glasses}</p></cf-theme>,
}));
```

The message speaks of callbacks and comparators, and the code has neither. This
works, with the object written in the attribute:

```text
<cf-theme theme={{ accentColor: { light: "#2a7fb8", dark: "#7cc4ee" } }}>
  <p>{s.glasses}</p>
</cf-theme>
```

The guide should say where its
constant belongs, or the compiler should accept a constant made of literals.

Confirmed by a second run.
