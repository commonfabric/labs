# Iframe showcase test map

Run `cf test patterns/showcase` for native scenarios. Run
`deno test -A --frozen --shuffle=108 patterns/showcase/iframe-*/*.test.mts` for
the browser-independent models and
`deno test -A --frozen --shuffle=108 patterns/showcase/iframe-guests.test.mts`
for the Chrome fixtures.

Each directory's `main.test.tsx` exercises the state and actions supplied to its
frame. For scenes with initial rows, `start` seeds them once and readers can
inspect the starter scene before an editor arrives. Browser modules use `.mts`
to keep them separate from the native compiler's entry discovery. The model
suites correspond by filename to the TypeScript suites under
`patterns-legacy/showcase`.

| Showcase             | Native and model coverage                                                                                 | Chrome gesture                                       |
| -------------------- | --------------------------------------------------------------------------------------------------------- | ---------------------------------------------------- |
| Firebreak Commons    | Crew preferences, log, replay, turn conflicts, board and renderer errors                                  | Advance turn                                         |
| Impossible Machine   | Module placement, parameters, wires, evaluation, interaction and canvas lifecycle                         | Step simulation, remove a conflicting wire           |
| Orbital Salvage Yard | Transform edits, claims, recovery, bookmarks, drag lifecycle and connector geometry                       | Select and rotate by handle                          |
| Ring Loops           | Starter notes, individual and batch edits, clearing, tempo, settings, layout, audio math and peer records | Adjust tempo by keyboard                             |
| Shared Tape Lab      | Cue edits, selection, confidence, durations, playback and waveform generation                             | Select a cue by handle                               |
| Signal Atlas         | Field data, routes, tab-local filters and viewport, per-user bookmarks and hypotheses                     | Choose a band, read the fieldbook and add a bookmark |

The Chrome suite loads each bundle as a classic script and checks messages
through a fixture port. The bundle gate checks script bytes. These checks
replace assertions about wrapper resources and mock Cell operations in
`main.test.tsx` and `guest.test.ts`. The compiled bridge has no Cell paths or
SQLite handle. Signal Atlas labels each per-user fieldbook for its owner. A
separate frame reads the selection and observations and can write only bookmarks
and hypotheses. The shared map receives no private rows. Ring Loops publishes
the latest pad strike, pointer and transport as one presence record. Firebreak
and Orbital use canvas rendering to fit the plan size limit.

Full interactive parity remains open for live multi-browser delivery, visual and
audio output, gesture races, teardown and error injection, and the React
embedded-control browser case. The fixture port cannot establish those
properties.
