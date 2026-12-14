# Project List test map

The [original test](../../../patterns/apps/project-list/main.test.tsx) has 12
assertion steps. The native cases split the external holder from the rendered
checklist. Both use the same project creation and toggle handlers.

| Original steps | Native case                 | Observations                                                                                                                                                                                                 |
| -------------- | --------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| 1–2            | [identity](holder.test.tsx) | Append First and Second in order. Save the first row in the session selection. Check its title and identity and that another writer has no selection.                                                        |
| 3–7            | [identity](holder.test.tsx) | Toggle index zero twice. Check both completion flags, reference equality and the value read through the saved reference. Repeat with the checkbox's row verb.                                                |
| 8–9            | [identity](holder.test.tsx) | Remove through the saved reference. Index five leaves Second present and incomplete.                                                                                                                         |
| 10–12          | [controls](main.test.tsx)   | Check the name. With Second in the list, press + Label and check both rows. Activate the new project's checkbox twice and remove Second. Check its control is gone and toggle Project 2 in its new position. |

[Numbering](main.test.tsx) exercises the other two add buttons, direct sends,
negative and past-end indices, and removal of one of two identically titled
projects. Writers can edit the list. Readers see updates and the tests require
policy refusals on all four verbs.

[LANG-3 and LANG-93](../../../docs/specs/compiled-row-runtime/02-pattern-language.md)
assign identity to the runtime. The row reference replaces the original random
`id` string. The original test seeds string IDs but compares and removes by
reference. The checklist accepts an optional title for named additions. All
three buttons omit it and use the current length plus one.
