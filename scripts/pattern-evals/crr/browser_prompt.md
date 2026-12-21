In eval_notes.json, also provide a browserProbe when the owner can exercise a
real goal on a fresh first open. Pick one deterministic interaction and verify
an observable change. For example, to check that adding a supply makes it
available for packing, include this property in the existing notes object.

```json
{
  "browserProbe": {
    "goal": "Add a supply and make it available for packing",
    "steps": [
      { "action": "fill", "name": "Supply name", "value": "Loppers" },
      { "action": "click", "name": "Add supply" }
    ],
    "expect": { "button": "Pack Loppers" }
  }
}
```

Use one to six actions, each with an exact accessible name. Use click on a
button, fill on a text field or select on a dropdown. For select, supply the
exact visible option label for cf-select or the option value for a native
select. Supply value for fill and select only. Expect a button by accessible name or text by its
exact visible string. The outcome must be absent before the last action and
visible afterward. A step or expectation inside a single guest frame also has
"guest": true. Use public synthetic inputs. Omit the probe if no meaningful
check is possible. Exclude selectors, scripts, file operations, navigation,
time dependencies and network or model calls. Keep every native test and gap
assessment independent of the probe.
