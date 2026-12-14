# Calendar test map

[Event Detail](event-detail.tsx) is independently usable. The calendar list
remains blocked. No original test is dropped.

| Original under `patterns/apps/calendar/`                                       | Native counterpart                                       | Coverage                                                                                                                             |
| ------------------------------------------------------------------------------ | -------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------ |
| [event-detail.test.tsx](../../../patterns/apps/calendar/event-detail.test.tsx) | [event-detail.test.tsx](event-detail.test.tsx) · `edits` | All 11 original assertion steps in order. Initial name and four fields, changed title and name, date, time, notes, then empty notes. |
| [calendar.test.tsx](../../../patterns/apps/calendar/calendar.test.tsx)         | [Open blockers](../PART2-REPORT-apps-a.md#calendar)      | All 29 steps remain open, including member creation, editing, sorting, grouping, and removal.                                        |

The additional `form` case uses all four rendered fields as a writer, checks
visibility across principals, requires a policy refusal on a reader write, and
clears the optional schedule and notes as the owner. The `excerpt` case checks a
time without a date and the summary boundary against full notes. The native
event verbs keep their named payloads. Form controls supply `value` through
their change bindings.
