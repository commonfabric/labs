Add a browserProbe to the same eval_notes.json object whenever the owner can
exercise a meaningful part of a goal on a fresh first open. Keep both native
fields and all gap reports. A probe cannot replace a native assertion.

Trace the initial view and the effect of each action in the supplied source.
Pick one deterministic interaction. If the full workflow needs another
person, a second tab or a model reply, look for an independent step the
owner can complete alone. Check the result of that step and describe only
what it verifies. Omit browserProbe if no meaningful check is possible.

Use names from the actual controls and public synthetic data. For example,
a native view with no gaps could produce the following notes.

```json
{
  "unexpressible": [],
  "nativeFellBackToGuest": false,
  "browserProbe": {
    "goal": "Create a label and make it available to rename",
    "steps": [
      { "action": "fill", "name": "Label name", "value": "Pewter" },
      { "action": "click", "name": "Create label" }
    ],
    "expect": { "button": "Rename Pewter" }
  }
}
```

Use one to six actions. Each must target one enabled control by its exact
accessible name at that step. Use click for a button, fill for a text field
and select for a dropdown. Supply value for fill and select only. For select
use the exact visible option label for cf-select or the option value for a
native select. Add `"guest": true` to each step or expectation inside a
single guest frame.

In expect, use `button` for an exact accessible name or `text` for an exact
visible string. Check that the outcome is absent immediately before the final
action and visible exactly once afterward. Avoid repeated labels, unchanged
controls and text already shown by an earlier step. Exclude selectors,
scripts, file operations, navigation, timing dependencies, network requests
and model calls.

When a native button opens the only guest, make that click the final step.
Use native steps throughout. Add `"guestAfterClick": "visible"` to
`browserProbe` and set `"guest": true` in `expect` for a result inside the
new guest. For a guest that closes when the host shows the result, use
`"guestAfterClick": "transient"` with a native expectation. Require the
completed result. A pending label, spinner or stop button cannot verify it.
Omit guestAfterClick when a guest is present on first open.
