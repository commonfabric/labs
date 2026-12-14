# Multi-option selection test map

The [original demo](../../../patterns/examples/multi-option-selection/main.tsx)
has no sibling test. The [native tests](main.test.tsx) cover the four public
values and the six controls that change them.

| Case           | Check                                                                                                                                                                                                                                                                                                                                 |
| -------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `synchronized` | The string menu, prefix search and horizontal radio group write one shared choice. Two writers see each other's selections and keep separate searches. Options match both label words and values such as `OPT_3`. An unmatched query hides all suggestions. Clearing through either the menu or the button restores the empty choice. |
| `menus`        | The number menu returns a number, the category menu returns a string, and all three tabs switch panels independently. A reader sees the shared choices.                                                                                                                                                                               |
| `verbs`        | Supplied initial values take effect. Direct sends select valid options, reject unknown values and refuse reader writes.                                                                                                                                                                                                               |

The controls use native elements. The compiler reports
`[Type error] unregistered component` for `cf-autocomplete`, `cf-radio-group`
and `cf-tabs`, and `[Type error] invalid attribute items` on the numeric
`cf-select` (LANG-52, LANG-55). The autocomplete shows matching options inline
and offers an explicit Clear selection button. The native tests cover selection
and filtering. They do not establish the component library's popup placement,
focus handling or keyboard shortcuts (LIFE-81).
