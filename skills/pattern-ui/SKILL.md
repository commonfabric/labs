---
name: pattern-ui
description: Design accessible controls and themed views for compiled patterns.
user-invocable: false
---

# Design a pattern view

Start with `docs/common/components/COMPONENTS.md` for controls and
`docs/common/patterns/style.md` for theme tokens. Check a property in the
authoring declarations and `runtime/client/src/render/sinks.ts`. Bind a handler
to the intended event and read the result from a view. Use session scope for a
temporary filter and user scope for a durable preference.

Try the first action by keyboard. Check its accessible name, focus after a
delta, empty state, refusal and success as two viewers. Use
`docs/development/UI_TESTING.md` for shadow roots and
`docs/development/pattern-tests.md` for actor assertions.
