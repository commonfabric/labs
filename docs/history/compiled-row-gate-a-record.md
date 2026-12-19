---
status: historical
created: 2026-12-12
archived: 2026-12-12
reason: "Local release measurements of hand-written plans and their document controls at Gate A."
---

# Compiled row runtime, Gate A

**Gate A remains open.** This run covers 133 pairs of native operations. The
table compares 19 server probes to the corresponding budgets. 13 probes exceeded
at least one budget. The remaining 14 targets lack paired measurements. Some
probes measure only part of the target. A time within budget on that part cannot
establish that the full operation passed. The decision remains with the owner.

The F6 single-sync median was 15.1147 ms. The F9 parallel wake median was
975.799 ms. Compare these with the 1.5 ms durable event and 40 ms parked fan-out
budgets. Disk costs on this machine limit what the local timings can establish
about the engine. The budgets remain unchanged.

## Reading the numbers

- Each pair is median / p95 in milliseconds, or the corresponding two speedups
  (document time divided by indexed time, calculated before rounding). A ratio
  below 1 means the document arm was faster. A dash means missing data or a zero
  denominator at timer resolution. Excess gives the amount over the
  [target](../specs/compiled-row-runtime/01-targets-and-measurement.md) in each
  percentile, with no tolerance.
- The M0 column adds the measured component percentiles using the floor formulas
  in the plan. The sums serve as reference costs only. Five cross-server targets
  belong to the later gate.
- The workload tables below give the sizes and counts for each probe. **Work**
  is rows read / pages read / member plans loaded / member plan evaluations /
  syncs, the upper median of each counter. Size means messages, linked spaces,
  members, topics, voters, directory rows or participating spaces as applicable.
  A fixed-size probe has no additional scale samples. Plans counts distinct
  member plans for mixed requests. Elsewhere it is one workload configuration.

## Target ledger

| Target                                                                                                                                                                                                            | Budget            | Rows                | Docs                | Speedup           | M0                                                         | Excess (ms)         | Probe                                     |
| ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------- | ------------------- | ------------------- | ----------------- | ---------------------------------------------------------- | ------------------- | ----------------------------------------- |
| Cold open of an existing Home or room                                                                                                                                                                             | 250 ms / 500 ms   | —                   | —                   | —                 | F16-browser + F9-single + F1-sqlite + F17 (incomplete)     | Unmeasured          | Browser                                   |
| First-time Home creation                                                                                                                                                                                          | 500 ms / 1 s      | —                   | —                   | —                 | F16-browser + F14 + F7 + F17 (incomplete)                  | Unmeasured          | Browser                                   |
| Shared edit, second viewer                                                                                                                                                                                        | 100 ms / 250 ms   | —                   | —                   | —                 | F16-browser + F5-native + F6 + F15 (incomplete)            | Unmeasured          | Browser                                   |
| Shared edit, local feedback                                                                                                                                                                                       | One frame / 50 ms | —                   | —                   | —                 | F5-wasm + F15 (incomplete)                                 | Unmeasured          | Browser                                   |
| Shared edit, durable confirmation                                                                                                                                                                                 | 100 ms / 200 ms   | —                   | —                   | —                 | F16-browser + F5-native + F6 (incomplete)                  | Unmeasured          | Browser                                   |
| Shared edit, convergence                                                                                                                                                                                          | 150 ms / 300 ms   | —                   | —                   | —                 | F16-browser + F5-native + F6 + F15c (incomplete)           | Unmeasured          | Browser                                   |
| One event: its handler, its CFC check, and one incremental derivation step                                                                                                                                        | 0.2 ms / 0.8 ms   | 0.0485 / 0.1325     | 0.045646 / 0.151459 | 0.941× / 1.143×   | F5-native = 4.1e-05 / 4.2e-05 ms                           | within / within     | server.handler 100 · Handler only         |
| The same, through the durable commit                                                                                                                                                                              | 1.5 ms / 4.0 ms   | 30.8595 / 53.105    | 13.971 / 26.0425    | 0.453× / 0.490×   | F5-native + F6 = 15.1148 / 24.3481 ms                      | +29.36 / +49.105    | topics.create 10000 · Direct write        |
| A burst of 100 concurrent events aimed at one pattern, until all are durably settled, with no commit rolled back for a conflict                                                                                   | 25 ms / 60 ms     | 208.969 / 527.679   | 75.8394 / 212.066   | 0.363× / 0.402×   | 100 × F5-native + F7 = 15.7718 / 25.6337 ms                | +183.97 / +467.68   | server.batch 100 · Serial handlers        |
| A two-hop join or walk over 2,000 rows, with no state kept for it                                                                                                                                                 | 0.4 ms / 1.0 ms   | 16.8899 / 21.4642   | 16.884 / 21.604     | 1.000× / 1.007×   | F3-single = 0.00225 / 0.002375 ms                          | +16.49 / +20.464    | server.join 2000 · Loaded relations       |
| The CFC check of a commit with 800 reads and 200 writes                                                                                                                                                           | 0.1 ms / 0.3 ms   | 0.0195 / 0.037333   | 0.019459 / 0.034708 | 0.998× / 0.930×   | F4 = 0.005292 / 0.005417 ms                                | within / within     | server.cfc 1000 · Kernel calls            |
| Read a 50-row window of a maintained view                                                                                                                                                                         | 0.1 ms / 0.4 ms   | 0.693666 / 1.09421  | 12.1176 / 14.7024   | 17.469× / 13.437× | F1-memory = 0.000417 / 0.000666 ms                         | +0.59367 / +0.69421 | topics.window 10000 · After filing        |
| Read a board summary of about 200 rows from a maintained view                                                                                                                                                     | 1.5 ms / 4.0 ms   | 0.74475 / 1.11563   | 11.9287 / 14.619    | 16.017× / 13.104× | F2-200 = 0.000625 / 0.000792 ms                            | within / within     | topics.summary 10000 · 200 activity rows  |
| Read a parked view that has not changed                                                                                                                                                                           | 0.02 ms / 0.1 ms  | 0 / 4.2e-05         | 4.1e-05 / 4.2e-05   | — / 1.000×        | F11 = 0 / 4.2e-05 ms                                       | within / within     | server.current 1000 · Position comparison |
| Bring a parked view up to date with 50 changes that concern it, among 10,000 commits that do not                                                                                                                  | 1.0 ms / 3.0 ms   | 0.2875 / 0.526417   | 0.253792 / 0.496792 | 0.883× / 0.944×   | F12 = 0.000292 / 0.000417 ms                               | within / within     | topics.catch_up 10000 · Fixed checkpoint  |
| Read a cold view once over 1,000 rows already in memory, writing nothing durable and retaining no heap after returning. A `skip` read that owes an audit record is a durable event and has that target (VIEW-10). | 1.5 ms / 4.0 ms   | 1.33858 / 1.70733   | 1.33865 / 1.76575   | 1.000× / 1.034×   | F2-1000 = 0.002917 / 0.004292 ms                           | within / within     | server.cold_view 1000 · Loaded relation   |
| Wake a space parked on disk, and return a read or fire a rule                                                                                                                                                     | 15 ms / 40 ms     | 21.1773 / 36.4429   | 31.8787 / 48.1925   | 1.505× / 1.322×   | F9-single + F1-sqlite = 28.2638 / 50.5084 ms               | +6.1773 / within    | topics.wake 10000 · Reopen in process     |
| A join across two spaces, or following a statement into another space                                                                                                                                             | 0.3 ms / 1.0 ms   | 0.445437 / 0.820875 | 10.8823 / 12.4879   | 24.431× / 15.213× | F3-cross = 0.002333 / 0.002458 ms                          | +0.14544 / within   | many.follow 10000 · One bound export      |
| A rule in one space fired by a commit in another, through both durable commits                                                                                                                                    | 3.0 ms / 8.0 ms   | 91.9741 / 349.479   | 80.0771 / 273.967   | 0.871× / 0.784×   | 2 × F5-native + F8 = 33.8925 / 54.043 ms                   | +88.974 / +341.48   | many.rule 2 · Direct handoff              |
| Read a summary and its labels from 100 spaces in parallel                                                                                                                                                         | 5 ms / 15 ms      | 82.5947 / 97.2806   | 74.3267 / 85.7332   | 0.900× / 0.881×   | F13 = 1.96125 / 2.83663 ms                                 | +77.595 / +82.281   | many.warm 100 · Repeated read             |
| The same when all 100 spaces start parked on local solid-state storage                                                                                                                                            | 40 ms / 100 ms    | 1424.29 / 2564.03   | 1401.68 / 2694.28   | 0.984× / 1.051×   | F9-parallel = 975.799 / 2210.13 ms                         | +1384.3 / +2464     | many.parked 100 · Reopen in process       |
| A 20-row window of a text search for three words over 100,000 rows of about 200 words each, of which up to 10,000 match, with no state kept for it                                                                | 8 ms / 20 ms      | —                   | —                   | —                 | F18-100000-10-classes (incomplete)                         | Unmeasured          | Search                                    |
| The same window of a maintained text search, after a commit that changes a searched field in a class the view reads                                                                                               | 8 ms / 20 ms      | —                   | —                   | —                 | F22-100000-10-classes + F18-100000-10-classes (incomplete) | Unmeasured          | Search                                    |
| A 20-row window of a nearest search over 50,000 vectors of 768 dimensions, with the relation in memory                                                                                                            | 10 ms / 25 ms     | —                   | —                   | —                 | F19-100000-10-classes (incomplete)                         | Unmeasured          | Search                                    |
| The same with the relation not loaded, through the vector index                                                                                                                                                   | 40 ms / 100 ms    | —                   | —                   | —                 | F20-100000-10-classes (incomplete)                         | Unmeasured          | Search                                    |
| One event that writes a searched field of about 200 words and the row's vector, through the durable commit                                                                                                        | 2.0 ms / 5.0 ms   | —                   | —                   | —                 | F5-native + F21 (incomplete)                               | Unmeasured          | Search                                    |
| Cold open of a list of 1,000 messages of 10 plans, from navigation to an interactive first screen of 50 messages                                                                                                  | 250 ms / 500 ms   | —                   | —                   | —                 | F16-browser + F9-single + F1-sqlite + F17 (incomplete)     | Unmeasured          | Browser                                   |
| The same when the 50 messages are of 50 plans and the client holds none of them                                                                                                                                   | 250 ms / 500 ms   | —                   | —                   | —                 | F16-browser + F9-single + F1-sqlite + F17 (incomplete)     | Unmeasured          | Browser                                   |
| Read a 50-row window of a maintained board of 10,000 topics, each of a different plan, ordered by a field of the interface                                                                                        | 0.1 ms / 0.4 ms   | 0.702708 / 1.63333  | 12.8885 / 20.5893   | 18.341× / 12.606× | F1-memory = 0.000417 / 0.000666 ms                         | +0.60271 / +1.2333  | board.window 10000 · After edit           |
| Wake that board from parked on disk, and return its first window                                                                                                                                                  | 15 ms / 40 ms     | 32.6068 / 57.6035   | 45.5568 / 74.6499   | 1.397× / 1.296×   | F9-single + F1-sqlite = 28.2638 / 50.5084 ms               | +17.607 / +17.603   | board.wake 10000 · Reopen in process      |
| One event that changes a topic's title, through the durable commit, with the board's order updated                                                                                                                | 1.5 ms / 4.0 ms   | 77.8144 / 111.546   | 19.2898 / 32.722    | 0.248× / 0.293×   | F5-native + F6 = 15.1148 / 24.3481 ms                      | +76.314 / +107.55   | board.edit 10000 · Direct write           |
| Adding a topic of a plan the space does not hold, where the process holds the verified plan by its hash, through the shape check and the durable commit                                                           | 2.0 ms / 5.0 ms   | 82.1185 / 160.175   | 26.1097 / 58.4545   | 0.318× / 0.365×   | 0.001 × F14 + F5-native + F6 = 15.1155 / 24.3491 ms        | +80.118 / +155.18   | board.add 10000 · Hot code                |
| Shared edit of a topic of a plan the second viewer's client does not hold, from the author's gesture to the second viewer seeing the board's row change                                                           | 100 ms / 250 ms   | —                   | —                   | —                 | F16-browser + F5-native + F6 + F15 (incomplete)            | Unmeasured          | Browser                                   |

## Fixed windows at three sizes

| Request             | Sizes              | Rows            | Pages        | Plans loaded | Syncs     |
| ------------------- | ------------------ | --------------- | ------------ | ------------ | --------- |
| fabrichat.cold_open | 30 / 120 / 10000   | 72 / 73 / 73    | 46 / 47 / 49 | 1 / 1 / 1    | 0 / 0 / 0 |
| fabrichat.send      | 30 / 120 / 10000   | 53 / 53 / 53    | 21 / 22 / 47 | 1 / 1 / 1    | 1 / 1 / 1 |
| topics.window       | 100 / 1000 / 10000 | 61 / 61 / 61    | 13 / 15 / 16 | 0 / 0 / 0    | 0 / 0 / 0 |
| topics.wake         | 100 / 1000 / 10000 | 76 / 76 / 76    | 36 / 37 / 39 | 0 / 0 / 0    | 0 / 0 / 0 |
| topics.catch_up     | 100 / 1000 / 10000 | 112 / 112 / 112 | 21 / 21 / 21 | 0 / 0 / 0    | 0 / 0 / 0 |
| many.follow         | 100 / 1000 / 10000 | 7 / 7 / 7       | 17 / 18 / 20 | 0 / 0 / 0    | 0 / 0 / 0 |

The indexed counts above show where the work changes. Only catch-up varies
unrelated commits while holding the number of entities fixed. The other probes
vary the number of source rows. The 30-message room has one thread-only reply
and returns 29 main messages. The board and Home matrices below vary plan count
and linked directories respectively.

## Measurement conditions

- Native release executable from source revision
  `3ef5705d9d452631cc7d4c03289ebf9f433c6eed`, tree
  `9f70d98b0dd212442bbb3b87effb15922beac8f7`. The main run began with staged
  tree `1f201082858d4038a32c2d2ac37656a4ee9d3a3e`. Adding the change-history
  test and rebuilding the primary executable produced the same SHA-256.
  Executable SHA-256
  `e018e6759e8929455e5c92d68a44d05b85d0270f59be3f87b6630a9ad439b194`. M0 source
  `3ef5705d9d452631cc7d4c03289ebf9f433c6eed`. Hardware was Apple M5 Max, 128
  GiB, macOS-27.2.1-arm64-arm-64bit-Mach-O. This is a local machine with other
  work running. Six selectors ran concurrently, including four mixed workers.
  The change probe ran separately with some overlap. The package tests
  overlapped part of the run. Contention affects these timings, especially file
  opens and syncs. The arms alternate first position in every successive pair.
  Each arm has 300 samples, p95 at rank 285. Only the warm parallel request has
  a separate priming read.
- Each committing arm uses the same file-backed SQLite binding with macOS
  fullfsync. The binding observed the full sync calls for stable media. The
  runner checks both sync counters on every pair. No power-loss test was
  performed. WAL resets, fixture writes and cleanup are outside the timer. A
  parked request uses SpaceLifecycle to reopen in the same process. The OS file
  cache was uncontrolled. This is weaker than a fresh process with empty client
  caches.
- Both arms use hand-written verified plans and deterministic local input. The
  control stores one JSON-encoded payload per entity in a bytes field, drops
  secondary indexes on the entity tables and checks the catalog. It scans,
  decodes, filters and sorts for non-key lookups. Engine metadata, grants,
  per-occurrence state, references, logs and plan catalogs use the common
  storage paths. These ratios include codec and access-path costs. They do not
  isolate the cost of an index instruction.
- The harness compares returned values, recorded host events and authorization
  outcomes and binding syncs for every pair. Some paths check policy inside the
  executor, some use public fixtures and host checks, and some have no recorded
  host decisions. The traces do not prove identical internal checks. There is no
  claim of a complete T-TGT-13 result, production compilation, full ACL or label
  coverage, or equivalence across native and Wasm builds. No present-runtime
  control was run. The document comparison is separate.
- No browser, wire, injected delay, fresh viewer or interactive screen was
  measured. The browser targets include the two first-screen alternatives,
  shared edits and mixed client delivery. Search at specification scale has no
  matched result here. TGT-1's full viewer/read matrix, three sizes for fixed
  probes, all unrelated-history variants and independent recomputation of every
  timed result are incomplete.

| Selector         | Load at start                                                     | Load at finish                                                    |
| ---------------- | ----------------------------------------------------------------- | ----------------------------------------------------------------- |
| M0               | 8:27 up 19 days, 16:56, 9 users, load averages: 64.14 39.82 27.57 | 8:34 up 19 days, 17:04, 9 users, load averages: 17.99 22.48 23.45 |
| changes          | 8:07 up 19 days, 16:36, 9 users, load averages: 23.07 17.52 17.43 | 8:20 up 19 days, 16:50, 9 users, load averages: 20.30 18.52 18.30 |
| document_control | 7:59 up 19 days, 16:29, 9 users, load averages: 14.98 17.78 18.55 | 8:05 up 19 days, 16:35, 9 users, load averages: 12.94 14.16 16.35 |
| fabrichat        | 7:59 up 19 days, 16:29, 9 users, load averages: 14.98 17.78 18.55 | 8:06 up 19 days, 16:35, 9 users, load averages: 18.97 15.47 16.75 |
| home             | 7:59 up 19 days, 16:29, 9 users, load averages: 14.98 17.78 18.55 | 8:18 up 19 days, 16:47, 9 users, load averages: 19.40 17.86 18.11 |
| many             | 7:59 up 19 days, 16:29, 9 users, load averages: 14.98 17.78 18.55 | 8:26 up 19 days, 16:56, 9 users, load averages: 78.98 40.25 27.35 |
| mixed            | 7:59 up 19 days, 16:29, 9 users, load averages: 14.98 17.78 18.55 | 8:14 up 19 days, 16:44, 9 users, load averages: 13.65 18.18 18.33 |
| server           | 7:59 up 19 days, 16:29, 9 users, load averages: 14.98 17.78 18.55 | 8:05 up 19 days, 16:35, 9 users, load averages: 13.02 14.22 16.41 |

## FabriChat

The verified send handler seeds messages. The most recent five include two
replies, a quote and a pattern reference. The main window excludes the
thread-only reply. Opening a thread reads its root, title, replies and composer
state. The host selects the thread and keeps the per-session count. Earlier
requests increase it from 30 to 60 even where the UI would hide the button.
Quote expansion updates private occurrence state. Both writes end with a screen
model read. The installed rich plan runs in the measurements. Fallback and a
second user's private state are tested separately.

At 120 and 10,000 messages the indexed open read 73 rows in each case and send
read 53 in each. Open read 47 and 49 pages respectively. Equal logical counts do
not fix page traffic, reopen time or scheduling. This run cannot attribute the
remaining timing difference to a single cause.

| Workload  | Request      | Size  | Plans | Rows               | Docs                | Speedup           | Row work    | Doc work        |
| --------- | ------------ | ----- | ----- | ------------------ | ------------------- | ----------------- | ----------- | --------------- |
| fabrichat | cold_open    | 30    | 1     | 41.4862 / 89.281   | 42.2741 / 91.8285   | 1.019× / 1.029×   | 72/46/1/1/0 | 149/35/1/1/0    |
| fabrichat | cold_open    | 120   | 1     | 32.2493 / 78.7258  | 33.3956 / 76.2726   | 1.036× / 0.969×   | 73/47/1/1/0 | 242/40/1/1/0    |
| fabrichat | cold_open    | 10000 | 1     | 21.3477 / 34.6912  | 33.1562 / 49.9924   | 1.553× / 1.441×   | 73/49/1/1/0 | 10122/700/1/1/0 |
| fabrichat | expand_quote | 30    | 1     | 24.1117 / 59.0097  | 24.8179 / 59.5794   | 1.029× / 1.010×   | 54/21/1/1/1 | 135/16/1/1/1    |
| fabrichat | expand_quote | 120   | 1     | 16.9962 / 27.6644  | 17.5664 / 29.7354   | 1.034× / 1.075×   | 55/22/1/1/1 | 228/21/1/1/1    |
| fabrichat | expand_quote | 10000 | 1     | 16.932 / 30.8971   | 29.5019 / 46.5064   | 1.742× / 1.505×   | 55/26/1/1/1 | 10108/682/1/1/1 |
| fabrichat | open_thread  | 30    | 1     | 0.720833 / 1.25617 | 0.626084 / 1.19104  | 0.869× / 0.948×   | 24/18/0/0/0 | 54/14/0/0/0     |
| fabrichat | open_thread  | 120   | 1     | 0.8465 / 1.37571   | 0.89225 / 1.45204   | 1.054× / 1.055×   | 24/19/0/0/0 | 144/19/0/0/0    |
| fabrichat | open_thread  | 10000 | 1     | 0.783979 / 1.29638 | 12.3089 / 15.8246   | 15.701× / 12.207× | 24/21/0/0/0 | 10024/679/0/0/0 |
| fabrichat | send         | 30    | 1     | 65.8773 / 187.433  | 24.4938 / 65.6385   | 0.372× / 0.350×   | 53/21/1/1/1 | 137/16/1/1/1    |
| fabrichat | send         | 120   | 1     | 35.1998 / 62.1182  | 17.1557 / 27.3396   | 0.487× / 0.440×   | 53/22/1/1/1 | 227/21/1/1/1    |
| fabrichat | send         | 10000 | 1     | 35.0734 / 84.1145  | 29.8227 / 49.3722   | 0.850× / 0.587×   | 53/47/1/1/1 | 10107/687/1/1/1 |
| fabrichat | show_earlier | 30    | 1     | 0.5195 / 0.788291  | 0.466021 / 0.704209 | 0.897× / 0.893×   | 52/21/1/1/0 | 133/16/1/1/0    |
| fabrichat | show_earlier | 120   | 1     | 0.916187 / 1.26179 | 0.945167 / 1.25504  | 1.032× / 0.995×   | 83/23/1/1/0 | 316/21/1/1/0    |
| fabrichat | show_earlier | 10000 | 1     | 0.934834 / 1.49187 | 12.7499 / 16.7959   | 13.639× / 11.258× | 83/25/1/1/0 | 10196/681/1/1/0 |

## Home

Creation admits one owner event, writes the profile, two default favorites,
managed and shared links, and instantiates HomeOverview and HomeItemShelf in one
durable batch. The shelf receives a writable boolean reference. Installation,
ingress reservation and post-commit inspection are untimed. This exercises
EventAdmission, excluding the full sequencer and onboarding UI.

Cold open returns one in-process response with the most recent favorites,
counts, all managed rooms and up to five joined rooms. The 5, 20 and 100 link
cases contact 5, 15 and 55 already-open directories. Offered links are excluded.
The indexed export decodes one matching row from eleven via `exec::across`. That
API requires an ordered index, so documents check the corresponding grant and
public class directly before returning the same fields. This path differs beyond
storage. Tab switch reads the favorites shelf. Writes measure owner operations.
Tests cover refusal.

| Workload | Request          | Size | Plans | Rows               | Docs                | Speedup         | Row work      | Doc work       |
| -------- | ---------------- | ---- | ----- | ------------------ | ------------------- | --------------- | ------------- | -------------- |
| home     | add_favorite     | 5    | 1     | 29.1386 / 50.4149  | 15.8063 / 26.5459   | 0.542× / 0.527× | 1/0/0/0/1     | 1/0/0/0/1      |
| home     | add_favorite     | 20   | 1     | 33.5802 / 57.8882  | 16.8197 / 31.0459   | 0.501× / 0.536× | 1/0/0/0/1     | 1/0/0/0/1      |
| home     | add_favorite     | 100  | 1     | 31.1596 / 59.8386  | 15.3198 / 33.688    | 0.492× / 0.563× | 1/0/0/0/1     | 1/0/0/0/1      |
| home     | cold_open        | 5    | 1     | 34.3008 / 59.5772  | 33.5869 / 62.5925   | 0.979× / 1.051× | 78/109/0/0/0  | 120/96/0/0/0   |
| home     | cold_open        | 20   | 1     | 41.6926 / 80.7738  | 43.4528 / 83.6731   | 1.042× / 1.036× | 163/249/0/0/0 | 295/226/0/0/0  |
| home     | cold_open        | 100  | 1     | 37.2528 / 59.1772  | 35.6167 / 57.9585   | 0.956× / 0.979× | 523/813/0/0/0 | 1015/751/0/0/0 |
| home     | create           | 5    | 1     | 65.8904 / 205.902  | 39.9345 / 124.9     | 0.606× / 0.607× | 0/0/0/0/1     | 0/9/0/0/1      |
| home     | remove_favorite  | 5    | 1     | 31.6368 / 50.8761  | 15.8171 / 26.2877   | 0.500× / 0.517× | 2/0/0/0/1     | 2/0/0/0/1      |
| home     | remove_favorite  | 20   | 1     | 35.7046 / 60.2728  | 17.8766 / 30.5433   | 0.501× / 0.507× | 2/0/0/0/1     | 2/0/0/0/1      |
| home     | remove_favorite  | 100  | 1     | 34.1581 / 63.7219  | 16.2526 / 32.91     | 0.476× / 0.516× | 2/0/0/0/1     | 2/0/0/0/1      |
| home     | tab_switch       | 5    | 1     | 0.65 / 1.14046     | 0.536209 / 0.942333 | 0.825× / 0.826× | 19/13/0/0/0   | 17/10/0/0/0    |
| home     | tab_switch       | 20   | 1     | 0.662854 / 1.14338 | 0.539937 / 0.963667 | 0.815× / 0.843× | 19/13/0/0/0   | 17/10/0/0/0    |
| home     | tab_switch       | 100  | 1     | 0.622625 / 1.10862 | 0.552604 / 1.03487  | 0.888× / 0.933× | 19/13/0/0/0   | 17/10/0/0/0    |
| home     | toggle_summaries | 5    | 1     | 25.9974 / 42.109   | 17.0325 / 27.9505   | 0.655× / 0.664× | 18/11/0/0/1   | 16/9/0/0/1     |
| home     | toggle_summaries | 20   | 1     | 27.9435 / 46.0532  | 18.5836 / 30.7862   | 0.665× / 0.668× | 18/11/0/0/1   | 16/9/0/0/1     |
| home     | toggle_summaries | 100  | 1     | 26.893 / 50.8538   | 19.509 / 35.8096    | 0.725× / 0.704× | 18/11/0/0/1   | 16/9/0/0/1     |

## Mixed List and Mixed Board

Generated verified executables have distinct lineages and hashes and a common
field layout. Setup bulk-loads code into the catalog and constructs instances
and stored projections. It checks member counts, code loads and evaluations. The
list orders by sequence and the board by title, each with a status filter.
Windows follow alternating edits of the first title. Wake reads a parked
database with the interface definition retained. Editing loads one plan using
the server loader and commits the projection. Its internal code reader does not
expose page and row work to this harness. Add checks a process-hot verified plan
absent from the space, commits an instance and projection and resets them
between samples. It excludes saving the new executable. Verification of unseen
code is timed separately.

The comparison omits computed, bound and overridden title variants, nested label
diversity, client plan transfer and search. The control evaluates the same
member for writes and scans entity documents for reads. Each row includes the
one-plan reference at that size for both arms.

| Workload | Request | Size  | Plans | 1-plan rows        | 1-plan docs       | Rows               | Docs              | Speedup           | Row work    | Doc work        |
| -------- | ------- | ----- | ----- | ------------------ | ----------------- | ------------------ | ----------------- | ----------------- | ----------- | --------------- |
| board    | add     | 1000  | 1     | 74.2191 / 164.272  | 25.5266 / 62.3662 | 74.2191 / 164.272  | 25.5266 / 62.3662 | 0.344× / 0.380×   | 0/35/0/1/1  | 0/8/0/1/1       |
| board    | add     | 1000  | 10    | 74.2191 / 164.272  | 25.5266 / 62.3662 | 65.7116 / 156.817  | 23.9135 / 48.8336 | 0.364× / 0.311×   | 0/36/0/1/1  | 0/9/0/1/1       |
| board    | add     | 1000  | 100   | 74.2191 / 164.272  | 25.5266 / 62.3662 | 61.5493 / 180.201  | 25.2194 / 57.1437 | 0.410× / 0.317×   | 0/37/0/1/1  | 0/10/0/1/1      |
| board    | add     | 1000  | 1000  | 74.2191 / 164.272  | 25.5266 / 62.3662 | 73.1241 / 130.507  | 23.6025 / 45.5993 | 0.323× / 0.349×   | 0/38/0/1/1  | 0/11/0/1/1      |
| board    | add     | 10000 | 1     | 66.539 / 119.15    | 22.9444 / 44.1438 | 66.539 / 119.15    | 22.9444 / 44.1438 | 0.345× / 0.370×   | 0/44/0/1/1  | 0/10/0/1/1      |
| board    | add     | 10000 | 10    | 66.539 / 119.15    | 22.9444 / 44.1438 | 60.7976 / 166.197  | 21.1504 / 48.6062 | 0.348× / 0.292×   | 0/45/0/1/1  | 0/11/0/1/1      |
| board    | add     | 10000 | 100   | 66.539 / 119.15    | 22.9444 / 44.1438 | 84.3175 / 210.743  | 28.4916 / 89.3724 | 0.338× / 0.424×   | 0/46/0/1/1  | 0/12/0/1/1      |
| board    | add     | 10000 | 10000 | 66.539 / 119.15    | 22.9444 / 44.1438 | 82.1185 / 160.175  | 26.1097 / 58.4545 | 0.318× / 0.365×   | 0/48/0/1/1  | 0/14/0/1/1      |
| board    | edit    | 1000  | 1     | 121.199 / 316.028  | 26.5847 / 65.1627 | 121.199 / 316.028  | 26.5847 / 65.1627 | 0.219× / 0.206×   | 6/27/1/1/1  | 6/9/1/1/1       |
| board    | edit    | 1000  | 10    | 121.199 / 316.028  | 26.5847 / 65.1627 | 59.7657 / 99.3442  | 19.2348 / 37.0323 | 0.322× / 0.373×   | 6/9/1/1/1   | 6/9/1/1/1       |
| board    | edit    | 1000  | 100   | 121.199 / 316.028  | 26.5847 / 65.1627 | 53.5651 / 91.7891  | 17.2463 / 28.9685 | 0.322× / 0.316×   | 6/9/1/1/1   | 6/9/1/1/1       |
| board    | edit    | 1000  | 1000  | 121.199 / 316.028  | 26.5847 / 65.1627 | 78.3121 / 127.525  | 21.3549 / 46.8628 | 0.273× / 0.367×   | 6/9/1/1/1   | 6/9/1/1/1       |
| board    | edit    | 10000 | 1     | 153.549 / 358.745  | 37.5783 / 94.3547 | 153.549 / 358.745  | 37.5783 / 94.3547 | 0.245× / 0.263×   | 6/53/1/1/1  | 6/16/1/1/1      |
| board    | edit    | 10000 | 10    | 153.549 / 358.745  | 37.5783 / 94.3547 | 52.0762 / 84.7785  | 19.0611 / 38.0547 | 0.366× / 0.449×   | 6/53/1/1/1  | 6/16/1/1/1      |
| board    | edit    | 10000 | 100   | 153.549 / 358.745  | 37.5783 / 94.3547 | 85.3966 / 194.348  | 22.8028 / 50.7829 | 0.267× / 0.261×   | 6/53/1/1/1  | 6/16/1/1/1      |
| board    | edit    | 10000 | 10000 | 153.549 / 358.745  | 37.5783 / 94.3547 | 77.8144 / 111.546  | 19.2898 / 32.722  | 0.248× / 0.293×   | 6/52/1/1/1  | 6/16/1/1/1      |
| board    | wake    | 1000  | 1     | 72.5841 / 167.092  | 79.1683 / 172.011 | 72.5841 / 167.092  | 79.1683 / 172.011 | 1.091× / 1.029×   | 74/36/0/0/0 | 1010/83/0/0/0   |
| board    | wake    | 1000  | 10    | 72.5841 / 167.092  | 79.1683 / 172.011 | 28.0241 / 47.5596  | 28.5475 / 45.9022 | 1.019× / 0.965×   | 74/35/0/0/0 | 1010/83/0/0/0   |
| board    | wake    | 1000  | 100   | 72.5841 / 167.092  | 79.1683 / 172.011 | 23.2228 / 47.9132  | 26.064 / 43.4897  | 1.122× / 0.908×   | 74/35/0/0/0 | 1010/83/0/0/0   |
| board    | wake    | 1000  | 1000  | 72.5841 / 167.092  | 79.1683 / 172.011 | 64.9224 / 155.746  | 64.0436 / 147.572 | 0.986× / 0.948×   | 74/35/0/0/0 | 1010/83/0/0/0   |
| board    | wake    | 10000 | 1     | 54.2651 / 127.74   | 71.543 / 145.505  | 54.2651 / 127.74   | 71.543 / 145.505  | 1.318× / 1.139×   | 74/37/0/0/0 | 10010/604/0/0/0 |
| board    | wake    | 10000 | 10    | 54.2651 / 127.74   | 71.543 / 145.505  | 34.3044 / 59.0281  | 50.2722 / 78.0175 | 1.465× / 1.322×   | 74/36/0/0/0 | 10010/604/0/0/0 |
| board    | wake    | 10000 | 100   | 54.2651 / 127.74   | 71.543 / 145.505  | 33.9286 / 58.5444  | 51.9645 / 85.87   | 1.532× / 1.467×   | 74/36/0/0/0 | 10010/604/0/0/0 |
| board    | wake    | 10000 | 10000 | 54.2651 / 127.74   | 71.543 / 145.505  | 32.6068 / 57.6035  | 45.5568 / 74.6499 | 1.397× / 1.296×   | 74/36/0/0/0 | 10010/604/0/0/0 |
| board    | window  | 1000  | 1     | 0.593979 / 1.51513 | 1.561 / 2.95967   | 0.593979 / 1.51513 | 1.561 / 2.95967   | 2.628× / 1.953×   | 67/19/0/0/0 | 1003/66/0/0/0   |
| board    | window  | 1000  | 10    | 0.593979 / 1.51513 | 1.561 / 2.95967   | 0.685291 / 2.04725 | 1.84217 / 5.95367 | 2.688× / 2.908×   | 67/18/0/0/0 | 1003/66/0/0/0   |
| board    | window  | 1000  | 100   | 0.593979 / 1.51513 | 1.561 / 2.95967   | 0.696105 / 3.10796 | 1.93717 / 7.96087 | 2.783× / 2.561×   | 67/18/0/0/0 | 1003/66/0/0/0   |
| board    | window  | 1000  | 1000  | 0.593979 / 1.51513 | 1.561 / 2.95967   | 0.656438 / 2.77525 | 1.8359 / 6.79729  | 2.797× / 2.449×   | 67/18/0/0/0 | 1003/66/0/0/0   |
| board    | window  | 10000 | 1     | 0.830375 / 30.6066 | 12.9819 / 42.64   | 0.830375 / 30.6066 | 12.9819 / 42.64   | 15.634× / 1.393×  | 67/20/0/0/0 | 10003/587/0/0/0 |
| board    | window  | 10000 | 10    | 0.830375 / 30.6066 | 12.9819 / 42.64   | 0.856062 / 12.0722 | 14.1688 / 29.0847 | 16.551× / 2.409×  | 67/19/0/0/0 | 10003/587/0/0/0 |
| board    | window  | 10000 | 100   | 0.830375 / 30.6066 | 12.9819 / 42.64   | 0.816437 / 8.7545  | 15.684 / 26.5832  | 19.210× / 3.037×  | 67/19/0/0/0 | 10003/587/0/0/0 |
| board    | window  | 10000 | 10000 | 0.830375 / 30.6066 | 12.9819 / 42.64   | 0.702708 / 1.63333 | 12.8885 / 20.5893 | 18.341× / 12.606× | 67/19/0/0/0 | 10003/587/0/0/0 |
| list     | add     | 1000  | 1     | 71.3434 / 175.779  | 25.1301 / 60.1115 | 71.3434 / 175.779  | 25.1301 / 60.1115 | 0.352× / 0.342×   | 0/35/0/1/1  | 0/8/0/1/1       |
| list     | add     | 1000  | 10    | 71.3434 / 175.779  | 25.1301 / 60.1115 | 63.8227 / 157.021  | 25.1026 / 44.4285 | 0.393× / 0.283×   | 0/36/0/1/1  | 0/9/0/1/1       |
| list     | add     | 1000  | 100   | 71.3434 / 175.779  | 25.1301 / 60.1115 | 62.6196 / 180.871  | 25.0846 / 53.1284 | 0.401× / 0.294×   | 0/37/0/1/1  | 0/9/0/1/1       |
| list     | add     | 1000  | 1000  | 71.3434 / 175.779  | 25.1301 / 60.1115 | 75.1028 / 131.009  | 24.9144 / 46.0327 | 0.332× / 0.351×   | 0/38/0/1/1  | 0/11/0/1/1      |
| list     | add     | 10000 | 1     | 66.8338 / 121.84   | 22.9841 / 44.3722 | 66.8338 / 121.84   | 22.9841 / 44.3722 | 0.344× / 0.364×   | 0/44/0/1/1  | 0/10/0/1/1      |
| list     | add     | 10000 | 10    | 66.8338 / 121.84   | 22.9841 / 44.3722 | 62.1188 / 148.84   | 23.7374 / 50.3065 | 0.382× / 0.338×   | 0/45/0/1/1  | 0/11/0/1/1      |
| list     | add     | 10000 | 100   | 66.8338 / 121.84   | 22.9841 / 44.3722 | 84.8955 / 201.78   | 29.1935 / 78.4521 | 0.344× / 0.389×   | 0/46/0/1/1  | 0/11/0/1/1      |
| list     | add     | 10000 | 10000 | 66.8338 / 121.84   | 22.9841 / 44.3722 | 86.4957 / 161.187  | 26.1165 / 52.759  | 0.302× / 0.327×   | 0/48/0/1/1  | 0/14/0/1/1      |
| list     | edit    | 1000  | 1     | 123.741 / 321.093  | 25.7849 / 65.0171 | 123.741 / 321.093  | 25.7849 / 65.0171 | 0.208× / 0.202×   | 6/27/1/1/1  | 6/9/1/1/1       |
| list     | edit    | 1000  | 10    | 123.741 / 321.093  | 25.7849 / 65.0171 | 57.2845 / 99.9544  | 18.2613 / 32.3791 | 0.319× / 0.324×   | 6/9/1/1/1   | 6/9/1/1/1       |
| list     | edit    | 1000  | 100   | 123.741 / 321.093  | 25.7849 / 65.0171 | 54.8815 / 122.2    | 17.5285 / 29.1891 | 0.319× / 0.239×   | 6/9/1/1/1   | 6/9/1/1/1       |
| list     | edit    | 1000  | 1000  | 123.741 / 321.093  | 25.7849 / 65.0171 | 74.4977 / 121.043  | 21.2196 / 40.3731 | 0.285× / 0.334×   | 6/9/1/1/1   | 6/9/1/1/1       |
| list     | edit    | 10000 | 1     | 152.708 / 321.899  | 34.6437 / 85.6208 | 152.708 / 321.899  | 34.6437 / 85.6208 | 0.227× / 0.266×   | 6/53/1/1/1  | 6/16/1/1/1      |
| list     | edit    | 10000 | 10    | 152.708 / 321.899  | 34.6437 / 85.6208 | 49.9334 / 80.9094  | 19.5454 / 35.0526 | 0.391× / 0.433×   | 6/53/1/1/1  | 6/16/1/1/1      |
| list     | edit    | 10000 | 100   | 152.708 / 321.899  | 34.6437 / 85.6208 | 87.5838 / 193.626  | 23.1866 / 47.3376 | 0.265× / 0.244×   | 6/52/1/1/1  | 6/16/1/1/1      |
| list     | edit    | 10000 | 10000 | 152.708 / 321.899  | 34.6437 / 85.6208 | 77.417 / 118.806   | 19.6078 / 37.1146 | 0.253× / 0.312×   | 6/53/1/1/1  | 6/16/1/1/1      |
| list     | wake    | 1000  | 1     | 75.0475 / 175.693  | 76.6379 / 161.477 | 75.0475 / 175.693  | 76.6379 / 161.477 | 1.021× / 0.919×   | 75/37/0/0/0 | 1010/83/0/0/0   |
| list     | wake    | 1000  | 10    | 75.0475 / 175.693  | 76.6379 / 161.477 | 27.5802 / 46.2963  | 30.1048 / 47.8784 | 1.092× / 1.034×   | 75/37/0/0/0 | 1010/83/0/0/0   |
| list     | wake    | 1000  | 100   | 75.0475 / 175.693  | 76.6379 / 161.477 | 23.4138 / 46.912   | 24.6375 / 42.1496 | 1.052× / 0.898×   | 75/37/0/0/0 | 1010/83/0/0/0   |
| list     | wake    | 1000  | 1000  | 75.0475 / 175.693  | 76.6379 / 161.477 | 67.2609 / 140.628  | 66.6087 / 143.239 | 0.990× / 1.019×   | 75/37/0/0/0 | 1010/83/0/0/0   |
| list     | wake    | 10000 | 1     | 55.7155 / 138.726  | 68.9245 / 166.624 | 55.7155 / 138.726  | 68.9245 / 166.624 | 1.237× / 1.201×   | 75/38/0/0/0 | 10010/604/0/0/0 |
| list     | wake    | 10000 | 10    | 55.7155 / 138.726  | 68.9245 / 166.624 | 34.5276 / 59.5876  | 50.1752 / 77.8497 | 1.453× / 1.306×   | 75/38/0/0/0 | 10010/604/0/0/0 |
| list     | wake    | 10000 | 100   | 55.7155 / 138.726  | 68.9245 / 166.624 | 33.9177 / 67.7813  | 51.4774 / 81.7468 | 1.518× / 1.206×   | 75/38/0/0/0 | 10010/604/0/0/0 |
| list     | wake    | 10000 | 10000 | 55.7155 / 138.726  | 68.9245 / 166.624 | 33.0912 / 63.409   | 45.6677 / 70.6439 | 1.380× / 1.114×   | 75/38/0/0/0 | 10010/604/0/0/0 |
| list     | window  | 1000  | 1     | 0.561271 / 1.39717 | 1.55373 / 2.81008 | 0.561271 / 1.39717 | 1.55373 / 2.81008 | 2.768× / 2.011×   | 68/20/0/0/0 | 1003/66/0/0/0   |
| list     | window  | 1000  | 10    | 0.561271 / 1.39717 | 1.55373 / 2.81008 | 0.683291 / 1.45271 | 1.85123 / 4.56288 | 2.709× / 3.141×   | 68/20/0/0/0 | 1003/66/0/0/0   |
| list     | window  | 1000  | 100   | 0.561271 / 1.39717 | 1.55373 / 2.81008 | 0.674312 / 2.38942 | 1.8754 / 6.32175  | 2.781× / 2.646×   | 68/20/0/0/0 | 1003/66/0/0/0   |
| list     | window  | 1000  | 1000  | 0.561271 / 1.39717 | 1.55373 / 2.81008 | 0.657042 / 2.43358 | 1.80748 / 6.79575 | 2.751× / 2.792×   | 68/20/0/0/0 | 1003/66/0/0/0   |
| list     | window  | 10000 | 1     | 0.819333 / 31.162  | 13.1576 / 40.599  | 0.819333 / 31.162  | 13.1576 / 40.599  | 16.059× / 1.303×  | 68/21/0/0/0 | 10003/587/0/0/0 |
| list     | window  | 10000 | 10    | 0.819333 / 31.162  | 13.1576 / 40.599  | 0.859792 / 12.6861 | 14.1548 / 27.5498 | 16.463× / 2.172×  | 68/21/0/0/0 | 10003/587/0/0/0 |
| list     | window  | 10000 | 100   | 0.819333 / 31.162  | 13.1576 / 40.599  | 0.800083 / 5.4925  | 15.4986 / 25.7823 | 19.371× / 4.694×  | 68/21/0/0/0 | 10003/587/0/0/0 |
| list     | window  | 10000 | 10000 | 0.819333 / 31.162  | 13.1576 / 40.599  | 0.697875 / 3.62325 | 12.7026 / 21.3109 | 18.202× / 5.882×  | 68/21/0/0/0 | 10003/587/0/0/0 |

| Workload | Request       | Size  | Plans | Rows                | Docs                | Speedup         | Row work  | Doc work  |
| -------- | ------------- | ----- | ----- | ------------------- | ------------------- | --------------- | --------- | --------- |
| mixed    | verify_unseen | 10000 | 10000 | 0.003625 / 0.005125 | 0.003625 / 0.005208 | 1.000× / 1.016× | 0/0/0/0/0 | 0/0/0/0/0 |

## Lunch Poll and Topics

The ten-voter, ten-option Lunch Poll fixture runs the cast handler and tally,
including labels, on a fresh full snapshot, commits one vote and recasts it.
Topics runs the filing handler with a supplied counter, stores the created row,
then reads 50 and up to 200 activity rows. At size 100 there are 101 available.
Wake reads 50 before filing. These writes bypass full event sequencing. Private
backlinks and concurrent filing are separate tests.

Catch-up size counts unrelated durable title commits to the last of 100 topics.
The Topics sequencer then commits 50 changes to the filing window. The indexed
arm reads the change range and refreshes 50 rows. The control scans documents
encoded from the same committed snapshot. Both reread a fixed checkpoint,
excluding change production and position advancement. This comparison covers
only the refresh read.

| Workload   | Request  | Size  | Plans | Rows                | Docs                | Speedup           | Row work     | Doc work        |
| ---------- | -------- | ----- | ----- | ------------------- | ------------------- | ----------------- | ------------ | --------------- |
| lunch_poll | cast     | 10    | 1     | 59.6855 / 154.528   | 27.1178 / 66.3921   | 0.454× / 0.430×   | 30/18/0/0/1  | 30/16/0/0/1     |
| lunch_poll | recast   | 10    | 1     | 64.3609 / 153.175   | 26.41 / 61.0039     | 0.410× / 0.398×   | 31/18/0/0/1  | 32/16/0/0/1     |
| topics     | catch_up | 100   | 1     | 0.513916 / 0.834958 | 0.444562 / 0.69925  | 0.865× / 0.837×   | 112/21/0/0/0 | 111/14/0/0/0    |
| topics     | catch_up | 1000  | 1     | 0.741041 / 3.10725  | 0.645083 / 3.00183  | 0.871× / 0.966×   | 112/21/0/0/0 | 111/14/0/0/0    |
| topics     | catch_up | 10000 | 1     | 0.2875 / 0.526417   | 0.253792 / 0.496792 | 0.883× / 0.944×   | 112/21/0/0/0 | 111/14/0/0/0    |
| topics     | create   | 100   | 1     | 39.05 / 105.753     | 16.1055 / 38.6356   | 0.412× / 0.365×   | 0/0/0/0/1    | 0/0/0/0/1       |
| topics     | create   | 1000  | 1     | 35.9138 / 63.968    | 15.3454 / 30.1211   | 0.427× / 0.471×   | 0/0/0/0/1    | 0/0/0/0/1       |
| topics     | create   | 10000 | 1     | 30.8595 / 53.105    | 13.971 / 26.0425    | 0.453× / 0.490×   | 0/0/0/0/1    | 0/0/0/0/1       |
| topics     | summary  | 100   | 1     | 0.557542 / 0.745209 | 0.413833 / 0.583667 | 0.742× / 0.783×   | 112/16/0/0/0 | 112/14/0/0/0    |
| topics     | summary  | 1000  | 1     | 0.861917 / 1.16004  | 1.69021 / 2.18562   | 1.961× / 1.884×   | 211/26/0/0/0 | 1012/78/0/0/0   |
| topics     | summary  | 10000 | 1     | 0.74475 / 1.11563   | 11.9287 / 14.619    | 16.017× / 13.104× | 211/26/0/0/0 | 10012/721/0/0/0 |
| topics     | wake     | 100   | 1     | 40.4953 / 96.1605   | 40.1167 / 95.5133   | 0.991× / 0.993×   | 76/36/0/0/0  | 126/31/0/0/0    |
| topics     | wake     | 1000  | 1     | 24.9279 / 41.9627   | 26.8599 / 41.7311   | 1.078× / 0.994×   | 76/37/0/0/0  | 1026/95/0/0/0   |
| topics     | wake     | 10000 | 1     | 21.1773 / 36.4429   | 31.8787 / 48.1925   | 1.505× / 1.322×   | 76/39/0/0/0  | 10026/738/0/0/0 |
| topics     | window   | 100   | 1     | 0.749916 / 1.24263  | 0.650292 / 1.18088  | 0.867× / 0.950×   | 61/13/0/0/0  | 112/14/0/0/0    |
| topics     | window   | 1000  | 1     | 0.757917 / 1.23412  | 1.87283 / 2.44083   | 2.471× / 1.978×   | 61/15/0/0/0  | 1012/78/0/0/0   |
| topics     | window   | 10000 | 1     | 0.693666 / 1.09421  | 12.1176 / 14.7024   | 17.469× / 13.437× | 61/16/0/0/0  | 10012/721/0/0/0 |

## Server computation and many spaces

The handler probe omits incremental maintenance. Batch runs 100 handlers
serially and upserts 100 rows in one transaction, excluding concurrent
admission. Join size is rows per input relation. Join and cold view use loaded
Topics worlds after checking document round trips. Their row counts are
evaluator scans. The two arms use identical loaded data. CFC measures 800 access
and 200 write checks over ten classes. Current compares a saved input position
in memory. None of these CPU-only comparisons measures storage speedup.

Follow probes one bound directory from a supplied link. Rule stages a handoff
with the source commit and submits to the destination, ending after the second
durable commit, before acknowledgment. It excludes scheduler dispatch and uses
the public class. Parallel reads use one worker per space, each fetching a
summary and its existence label. Parked workers close their spaces between
samples. Warm workers reuse them.

| Workload | Request   | Size  | Plans | Rows                | Docs                | Speedup           | Row work        | Doc work        |
| -------- | --------- | ----- | ----- | ------------------- | ------------------- | ----------------- | --------------- | --------------- |
| many     | follow    | 100   | 1     | 0.204938 / 0.442666 | 0.254146 / 0.436166 | 1.240× / 0.985×   | 7/17/0/0/0      | 105/18/0/0/0    |
| many     | follow    | 1000  | 1     | 0.288834 / 0.607959 | 1.15883 / 1.71267   | 4.012× / 2.817×   | 7/18/0/0/0      | 1005/66/0/0/0   |
| many     | follow    | 10000 | 1     | 0.445437 / 0.820875 | 10.8823 / 12.4879   | 24.431× / 15.213× | 7/20/0/0/0      | 10005/568/0/0/0 |
| many     | parked    | 5     | 1     | 92.1234 / 145.266   | 89.2776 / 168.397   | 0.969× / 1.159×   | 70/155/0/0/0    | 115/150/0/0/0   |
| many     | parked    | 20    | 1     | 309.646 / 569.392   | 304.893 / 592.843   | 0.985× / 1.041×   | 280/620/0/0/0   | 460/600/0/0/0   |
| many     | parked    | 100   | 1     | 1424.29 / 2564.03   | 1401.68 / 2694.28   | 0.984× / 1.051×   | 1400/3100/0/0/0 | 2300/3000/0/0/0 |
| many     | rule      | 2     | 1     | 91.9741 / 349.479   | 80.0771 / 273.967   | 0.871× / 0.784×   | 13/0/0/0/2      | 13/0/0/0/2      |
| many     | warm      | 5     | 1     | 3.89285 / 5.09071   | 3.5076 / 4.44729    | 0.901× / 0.874×   | 35/75/0/0/0     | 80/70/0/0/0     |
| many     | warm      | 20    | 1     | 15.0546 / 17.5708   | 13.739 / 15.929     | 0.913× / 0.907×   | 140/300/0/0/0   | 320/280/0/0/0   |
| many     | warm      | 100   | 1     | 82.5947 / 97.2806   | 74.3267 / 85.7332   | 0.900× / 0.881×   | 700/1500/0/0/0  | 1600/1400/0/0/0 |
| server   | batch     | 100   | 1     | 208.969 / 527.679   | 75.8394 / 212.066   | 0.363× / 0.402×   | 100/0/0/0/1     | 100/0/0/0/1     |
| server   | cfc       | 1000  | 1     | 0.0195 / 0.037333   | 0.019459 / 0.034708 | 0.998× / 0.930×   | 0/0/0/0/0       | 0/0/0/0/0       |
| server   | cold_view | 100   | 1     | 0.109354 / 0.177375 | 0.109438 / 0.196875 | 1.001× / 1.110×   | 100/0/0/0/0     | 100/0/0/0/0     |
| server   | cold_view | 1000  | 1     | 1.33858 / 1.70733   | 1.33865 / 1.76575   | 1.000× / 1.034×   | 1000/0/0/0/0    | 1000/0/0/0/0    |
| server   | cold_view | 10000 | 1     | 16.1848 / 18.3929   | 16.1323 / 18.4436   | 0.997× / 1.003×   | 10000/0/0/0/0   | 10000/0/0/0/0   |
| server   | current   | 1000  | 1     | 0 / 4.2e-05         | 4.1e-05 / 4.2e-05   | — / 1.000×        | 0/0/0/0/0       | 0/0/0/0/0       |
| server   | handler   | 100   | 1     | 0.0485 / 0.1325     | 0.045646 / 0.151459 | 0.941× / 1.143×   | 0/0/0/0/0       | 0/0/0/0/0       |
| server   | join      | 20    | 1     | 0.077292 / 0.135083 | 0.0772915 / 0.15125 | 1.000× / 1.120×   | 60/0/0/0/0      | 60/0/0/0/0      |
| server   | join      | 200   | 1     | 0.870355 / 1.381    | 0.886458 / 1.40717  | 1.019× / 1.019×   | 600/0/0/0/0     | 600/0/0/0/0     |
| server   | join      | 2000  | 1     | 16.8899 / 21.4642   | 16.884 / 21.604     | 1.000× / 1.007×   | 6000/0/0/0/0    | 6000/0/0/0/0    |

## Reproduction

From `runtime/core`, run `python3 workloads/document_control/record.py --verify`
to check the committed figures and regenerate the tables in memory. Use
`python3 workloads/document_control/record.py --run /tmp/new-gate-a` from a
clean checkout for fresh evidence in a new directory. This leaves the historical
record untouched. Individual selectors run with
`cargo run --release --locked -p commonfabric-core-workloads --example gate-a -- fabrichat`,
substituting any selector except changes or M0 from the load table. For changes
use
`cargo test --release --locked -p commonfabric-core-workloads --test gate-a-parked -- --measure`.
For M0 use
`cargo run --release --locked -p commonfabric-core-floors -- F1 F2 F3 F4 F5 F6 F7 F8 F9 F11 F12 F13 F14`.
Input generators live under `workloads/` in `fabrichat/room.rs`,
`home/house.rs`, `mixed/collection.rs` and `document_control/harness/`. The four
`figures.release.jsonl` files retain the measurements. M0 samples are in
`document_control/floors.release.jsonl`.
