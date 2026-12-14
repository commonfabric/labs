# Wave 83d · Apps

**0 rebuilt, 11 blocked.** All 281 assertion steps in 22 original test files
remain open. Counts include repeated steps. Each row names the first diagnostic
on a reduced requirement probe at seed 0. All stopped at compile time (exit 2).
No probe contributes a passing app test.

| App              | Files / steps | Status  | Requirement and original behavior                                                                                                         | First diagnostic                                                                                     |
| ---------------- | ------------: | ------- | ----------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------- |
| Bookmarks        |         1 / 9 | Blocked | LANG-55. Search and removal check the count and URLs of `cf-link-preview` cards.                                                          | `probe.tsx:4:53 [Type error] unregistered component`                                                 |
| Budget Tracker   |        3 / 28 | Blocked | LANG-23, LANG-27. Protect `description` with `Confidential<string, readonly ["expense-note"]>` while amounts remain available for totals. | `probe.tsx:1:1 [PLAN-50] unresolved Confidential policy on entry#default.expenses.description`       |
| Habit Tracker    |        1 / 36 | Blocked | LIFE-81, LIFE-83. Read the rendered day cell's `style.backgroundColor` before and after completion.                                       | `probe.test.tsx:7:22 [LIFE-78] expected an instance export`                                          |
| Shopping List    |        4 / 38 | Blocked | LANG-55, LANG-56. Submit Tea through the `cf-message-input` send event in the view suite.                                                 | `probe.tsx:5:41 [Type error] unregistered component`                                                 |
| Star Chart       |        2 / 28 | Blocked | LANG-47, VIEW-33. Recover the viewer's local day from the five-minute clock after unpinning.                                              | `probe.tsx:3:26 [Unresolved type] unsupported constructor Date` at `new Date(s.ms).getFullYear()`    |
| Cozy Poll        |        5 / 51 | Blocked | LIFE-81, LIFE-83. After a yellow vote, compare the green chip's opacity in Pho and Ramen.                                                 | `probe.test.tsx:7:22 [LIFE-78] expected an instance export`                                          |
| Cheeseboard      |         1 / 3 | Blocked | LANG-65, LANG-66, EFFECT-21. Send the schedule URL and token limit in a web-read POST and decode the response.                            | `probe.tsx:1:1 [PLAN-61] unsupported fetchJson option body`                                          |
| Codenames Helper |        1 / 40 | Blocked | LANG-55, LANG-56. Upload board and key photos through `cf-image-input`, including an upload without a timestamp.                          | `probe.tsx:3:21 [Type error] unregistered component`                                                 |
| Reward Spinner   |        1 / 18 | Blocked | LANG-33. Draw the weighted prize and reel from the event's seeded source.                                                                 | `probe.tsx:4:10 [PLAN-4] call a resolved helper` at `s.roll=ctx.random()`                            |
| Activity Log     |         1 / 7 | Blocked | LANG-47, VIEW-33. Format the summary timestamps for the viewer.                                                                           | `probe.tsx:3:33 [Unresolved type] unsupported constructor Date` at `new Date(s.ms).toLocaleString()` |
| Contacts         |        2 / 23 | Blocked | LANG-109. Populate both writable `cf-select` relationship pickers from the contacts.                                                      | `probe.tsx:6:32 [Type error] invalid attribute items`                                                |

## Verification

Base `83d1c5eea3`. The apps and
[product](../product/PART2-REPORT-product.md#wave-83d-addendum) probes used
`cf-row test --json` with the prebuilt
`compiled-row-v2/runtime/core/target/debug/cf-row`, SHA-256
`72f3067ff4b4973052f77b21a2c8313d0083c84d0c5652342900e0593e3ef0d4`. Locations
refer to temporary probe files removed after testing.

- The full existing suite passed at seed 0. The 74 `*.test.tsx` files passed
  193/193 cases and the four `*.test.ts` files passed 28/28. The seven fixture
  cases below are included in the 193. Neither batch adds a test file.
- [Native mocks](../../base/pattern-language/src/test.ts) queue replies per sink
  in request order. The existing
  [HTTP suite](../examples/fetch-json/fetch-mock.test.tsx) passed 3/3 and the
  [model suite](smart-rubric/extraction.test.tsx) passed 4/4. These cover queued
  success and failure responses. They do not establish URL or prompt matching.
  The [HTTP compiler](../../runtime/core/compiler/src/lower/effects.rs) limits
  derived reads to GET. A handler's mutation does not return the web-read
  response to the view.
- The original fixture arrays fail independently on a passing test. Adding
  `export const fetchMocks = [...]` gives
  `probe.test.tsx:3:27 [LIFE-78] expected a call`. For `llmMocks` the result is
  `probe.test.tsx:3:25 [LIFE-78] expected a call`. The native LIFE-83 step is
  `mock(sink, response)`.
- Both style probes pass when reading the app name. Reading
  `control("cell", "14").style.backgroundColor` or `button("Love it").style`
  fails.
  [LIFE-81](../../docs/specs/compiled-row-runtime/13-lifecycle-and-migration.md#pattern-tests)
  excludes styles from native observations. A computed color alone cannot verify
  the rendered binding.
- [LANG-33](../../docs/specs/compiled-row-runtime/02-pattern-language.md#handlers)
  requires replayable draws. The same isolated call fails for Dice Roller.
  [VIEW-33](../../docs/specs/compiled-row-runtime/07-queries-views-and-rules.md)
  requires explicit locale and time zone parameters for viewer-local dates.

## Wave 84c

Two of the five apps revisited pass all 45 original assertion steps. The three
remaining apps stop at the following requirements on reduced compiler probes.
The probes are excluded from the native test count.

| App            | Original steps | Native result                                                                                                                                                                                                            |
| -------------- | -------------: | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Bookmarks      |              9 | `bookmarks/main.test.tsx` passes. It sends URLs through the message input, checks preview counts and ordered URLs, and removes cards with and without a filter.                                                          |
| Habit Tracker  |             36 | `habit-tracker/main.test.tsx` and `holder.test.tsx` pass. They check daily toggles, retained log identity and removal, streaks, inline day colors and the add form. An extra case crosses UTC midnight.                  |
| Shopping List  |             38 | The message input can send Tea. Per-item `generateObject` in the aisle map fails with `use a derived request in the pattern body`. Opening Store Mapper also requires `navigateTo` (`no authoring export navigateTo`).   |
| Reward Spinner |             18 | Empty and populated history require `[FS].content` (`no authoring export FS`). Reading a viewer-local year with `new Date(ms).getFullYear()` fails with `unsupported constructor Date`.                                  |
| Cozy Poll      |             51 | The join card embeds the profile creation and selection UI. The compiler reports `no authoring export wish`. Reading `profile[UI]` from a guarded profile `Wish` input fails with `Binding is not assignable to Number`. |
