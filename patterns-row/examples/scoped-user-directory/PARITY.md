# Scoped user directory

[The original test](../../../patterns/examples/scoped-user-directory/main.test.tsx)
has seven assertion steps. The [linked case](main.test.tsx) covers all seven.

| Steps | Checks                                                                                                   |
| ----- | -------------------------------------------------------------------------------------------------------- |
| 1–2   | The shared count is zero and the viewer has no entry.                                                    |
| 3–5   | Joining as Alex yields one shared entry and Alex on both the viewer's pointer and the ordered directory. |
| 6–7   | Renaming through the pointer changes both readings to Alexander.                                         |

The [directory](main.tsx) exposes the shared rows as `users` and the viewer's
selected row as `me`. The ordered `names` and `myDisplayName` read the same
fields independently. The native runner reports
`unsupported export Record({"displayName": String})` when comparing a populated
row to a literal. The test compares every name and checks the selected row's
identity against the last shared row.

The per-user selection holds at most one link after a join. The
[namesakes case](main.test.tsx) checks independent links when names repeat, a
second join by one writer, trimmed and empty names, and refused writes by a
reader and an outsider. The view shows the count and own name. Both actions are
verbs with no rendered controls.
