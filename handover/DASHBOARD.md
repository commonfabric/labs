# Runtime Features Dashboard

> **Last updated:** 2027-01-02 08:28 (UTC-5) · **Tracking branch:** `codex/runtime-features-plan` · **`main` head:** `5a0f0325c1` (**268 PRs LANDED!! — Batch #103 8/8 GREEN (`#11164` Berni Q12A: tell clients no position of a space, with −640 B `decodedJs` trim!) & Batch #102 8/8 GREEN (`#11664` Runtime-Layers `1.3` KEYSTONE!) · `59 / 59 (100.0%!!)` instant clicks (`18.3 ms` med / `36.2 ms` p95) · Warm+Press `1,012` rows (`−94.2%` cumulative, 17.4× fewer rows!) · `73.5` Runtime-Layers changes on `main`!!**) · **Live on Watershed (`toolshed`):** `755e267925`
>
> **Active Codex workers (`gpt-6.3-astra` `xhigh`, 5/5 active — `112 GiB` free disk):**
> - **Landed on `main` (268 PRs!!):**
>   - *Security, Upgrades & Layers:* `#11483` (Q1), `#11434`, `#11535`, `#11511`, **`#11237`**, **`#11226`**, **`#11560`**, **`#11552`**, **`#11553`**, **`#11551`** (`14.5`), **`#11558`** (`15.8`), **`#11571`** (`15.7`), **`#11572`** (`11.2`), **`#11296`** (`12.7a`), **`#11576`** (`11.3`), **`#11573`** (`7.5`), **`#11248`** (`3.1`), **`#11451`** (`2.5a`), **`#11559`** (`12.3` Step 1), **`#11582`** (`12.1`), **`#11595`** (**Embedding `12.3`**), **`#11630`** (**Embedding `12.4`**), **`#11640`** (relayed Home `mount-reuse` fix), **`#11592`** (`16.1`) + **`#11593`** (`16.2`), **`#11577`** (`11.6a`), **`#11575`** (`11.5a`), **`#11631`** (`11.11`), **`#11635`** (`11.4`), **`#11628`** (`1.2`), **`#11312`** (`13.9`), **`#11617`** (**Runtime-Layers `5.1`**), **`#11644`** (**Runtime-Layers `10.1` `cf-access`**), **`#11642`** (**Runtime-Layers `6.5`**), **`#11650`** (**Runtime-Layers `1.11`**), **`#11637`** (**Runtime-Layers `11.7`**), **`#11633`** (**Runtime-Layers `10.2`**), **`#11659`** (**Runtime-Layers `5.12`**), **`#11212`** (**Runtime-Layers `4.6`**), **`#11641`** (**Runtime-Layers `12.7b`**), **`#11629`** (**Runtime-Layers `6.7` keystone: `agent()` outbox**), **`#11643`** (**Runtime-Layers `8.11`**: observation labels on outcomes), **`#11426`** (**Runtime-Layers `4.1` KEYSTONE**: `Observed`/`computed`/`passed_on`, `-1.47%` Scan CPU!), **`#11479`** (SIDE-185: isolate per-event notes), **`#11681`** (**Runtime-Layers `5.2`**: compare queue & directory for same event), **`#11150`** (**Runtime-Layers `8.5` KEYSTONE**: press gives a command; unblocks `8.6` → `8.8`/`8.9`!), **`#11772`** (**Berni Q9**: pin merged `specs#169` CFC ruling & drop `SPEC-PENDING` for `8.5`!), **`#11303`** (**Runtime-Layers `8.1` KEYSTONE**: hold every read of a session to its limit in the kernel; unblocks `8.2` → `8.9`/`8.12`/`11.8`!), **`#11690`** (**Runtime-Layers `15.1`+`11.1`**: remove outdated ruling markers & deployment-setting text; unlocks `15.3`!), **`#11686`** (**Runtime-Layers `6.2b`**: role follows from where the answer is written!), **`#11638`** (**Runtime-Layers `7.1` KEYSTONE**: Home takes questions & shows authors; unlocks `7.7`!), **`#11688`** (**Runtime-Layers `9.1`**: fifth place of `places`!), **`#11710`** (**Runtime-Layers `15.3`**: update requirements that contradict the guide!), **`#11684`** (**Runtime-Layers `12.7c`**: sub-pattern keeps state of its own; unlocks `12.7d`!), **`#11689`** (**Runtime-Layers `8.3`**: evidence decides, not the session!), **`#11698`** (**Runtime-Layers `9.10`**: remove **9,826 net lines** of unused old peer protocol + two-server `cf:direct-event` regression!), **`#11712`** (**Runtime-Layers `8.2` part 1**: mark verb-calling events with `Authority::Export`; unlocks `8.2` part 2!), **`#11699`** (**Runtime-Layers `5.3` KEYSTONE**: event dependencies & page refresh in directory; unlocks `5.4a` → `9.2`/`5.6`/`5.7`!), **`#11700`** (**Runtime-Layers `8.6` KEYSTONE**: remove command-surface settings so any press gives a command; unlocks `8.8`/`8.9`!), **`#11693`** (**Runtime-Layers `9.12`**: run rules that read another instance of their space!), **`#11678`** (**Runtime-Layers `10.3` KEYSTONE**: invite, remove & leave in one press from any pattern!), **`#11263`** (**Runtime-Layers `13.1` KEYSTONE**: a stored value has the readers of its place; unblocks `2.5b`, `4.7`, `13.3`, `13.10`, `10.5`!), **`#11482`** (**SIDE-122**: session-scoped waiting answers; closed `#11154`, unblocks `#11517` & `9.3a`!), **`#11517`** (**SIDE-527**: keep session's limits with its calls into other spaces!), **`#11716`** (**Runtime-Layers `7.6`**: define default roots as signed data!), **`#11701`** (**Runtime-Layers `5.5` KEYSTONE**: route collaborative text edits through the directory!), **`#11715`** (**Runtime-Layers `7.7`**: draw author names beside text from the label using `cf-author`!), **`#11697`** (**Runtime-Layers `6.2c`**: run embedding services on the server for semantic search!), **`#11694`** (**Runtime-Layers `4.2` KEYSTONE**: values from other instances & choices in a query keep their author!), **`#11736`** (**Runtime-Layers `4.7`**: allow editing one's own words & authoring instance inputs!), **`#11735`** (**Runtime-Layers `12.7d`**: sub-pattern state in computed lists & value-chosen patterns!), **`#11751`** (**Runtime-Layers `15.4`**: cite the CFC sections behind module 08!), **`#11750`** (reconcile landed runtime-layers docs!), **`#11752`** (**Runtime-Layers `1.1b`**: record role, session & unsupported refusal classes in log!), **`#11745`** (**Runtime-Layers `9.3a`**: run waiting work in its own space without an open page!), **`#11757`** (**Runtime-Layers `5.4e`**: call a new instance from the handler that creates it!), **`#11310`** (**Runtime-Layers `2.5b`**: a replaced value does not limit the other writes!), **`#11760`** (**Runtime-Layers `1.7`**: reject cross-space reads without a link at the store boundary!), **`#11762`** (**Runtime-Layers `8.7`**: check outgoing harness calls at one gate!), **`#11764`** (**Runtime-Layers `5.6` part 1**: reuse event labels & open-list rows — **85,000× fewer decoded rows (`170,005 → 2`)** & **2,073× fewer SQLite read steps (`8,024,279 → 3,870`)** on 10k-row 20-page directory turns!!), **`#11785`** (**Runtime-Layers `5.6` timing gate PASSED ALL 16/16 cells (`+9.11%` repeat / `+8.12%` pooled `<= +10%`)!!** Unlocks `5.7` deleting 2,700 lines of duplicate queue once Claude's `#11792` `5.4d` lands!), **`#11768`** (**Runtime-Layers `5.4c`**: let a branch event call other instances in its space!), **`#11759`** (**Runtime-Layers `9.2` KEYSTONE**: commit local writes & queue several cross-space calls in one press — unlocks `9.3b`, `9.4`, `9.11`, `10.4`!!), **`#11773`** (**Berni Q16 / Runtime-Layers `13.2`**: explain refused writes & require the declared press to delete a row!), **`#11774`** (**Berni Q13/Q8**: list plan comparison in `AGENTS.md` CI checks!), **`#11498`** (check access to parked space before opening!), **`#11431`** (install an accepted release again after a restore!), **`#11730`** (**Berni `top/4662` Follow-Up**: kernel `Caveat` / untrusted-text tainting for connector & standing-share rows + harness quoting!), **`#11717`** (**Harness skills follow-ups**: explicit `/name` invocation, 256 files / 16 MiB packages, accurate `not-found` errors!), **`#11718`** (**Intention Engine Item 4**: report structured failure class to patterns!), **`#11529`** (Intention Engine plan wording!), **`#11720`** (**Berni `top/4662` & `top/4900` Task 2**: Home `resources` Wish provider!), **`#11719`** (**Berni `top/4662` Task 1 `SHARE-3`**: allow reviewed invitation links to grant space ownership!), **`#11722`** (**Berni `top/4662` & `top/4900` Task 3 — ALL 4/4 COMPLETE!!**: `PerUser` directory indexing for handler `RowSeek` & sorted/filtered view windows — 3 rows / 1 decoded / 0 sorts on 10,001 personal rows!), **`#11815`** (**Runtime-Layers `9.11` KEYSTONE**: `createSpace(root)` in handlers — unlocks `10.4` The sidebar shows Home!!), **`#11664`** (**Runtime-Layers `1.3` KEYSTONE**: only the kernel can give a refusal the reason `label` — unlocks `1.4` & `#11727` `8.2` Part 2 → `#11737` `8.12`!!), **`#11164`** (**Berni Q12A**: tell clients no position of a space, closing 2 privacy leaks cleanly with −640 B `decodedJs`!), **`#11362`** (Q6), **`#11513`** (Q8 + **`6.2a`**), **`#11283`**, **`#11326`**, **`#11547`**, **`#11257`**, **`#11047`**, **`#11441`**, `#11548`.
>   - *Speed & Instant Clicks:* `#11398`, `#11400`, `#11402`, **`#11534`**, **`#11538`**, `#11490`, **`#11509`**, **`#11351`**, `#11512`, **`#11541`**, **`#11540`** (Step 1), **`#11557`** (Step 2), **`#11597`** (Step 3), **`#11604`** (**INSTANT CLICKS STEP 4!!**), **`#11373`** (Q7: reload wire bytes `-34.7%`!), **`#10976`**, **`#11448`**, **`#11266`**, **`#11549`**, **`#11545`**, **`#11389`**, **`#11348`**, **`#11387`**, **`#11554`**, **`#11393`**, **`#11555`**, **`#11556`**, **`#11294`**, **`#11408`**, **`#11561`**, **`#11519`**, **`#11342`**, **`#11543`**, **`#11217`** + **`#11497`** + **`#11494`**, **`#11295`**, **`#11289`**, **`#11602`**, **`#11612`**, **`#11615`**, **`#11616`**, **`#11618`** (Battleship Reset `-47.4%`), **`#11623`** (Lunch Poll `-48.4%` / `-98.1%` total!), **`#11632`** (Embedding `12.4` 200×100: **2,275× fewer opening rows**), **`#11645`** (Perf Wave 5: `-14.3%` reload rows, `84→66.8 ms`), **`#11646`** (Perf Wave 5: `-72.0%` Long List VM steps), **`#11647`** (Embedding `12.4` same-space open `-20–25%`), **`#11648`** (**Perf Wave 6**: Budget Tracker reload rows `200 → 157 [-21.5%]`, writer `99 → 56`), **`#11676`** (**Perf Wave 7 / `12.4`**: check page during mount & paint visible parts before nearby ones), **`#11683`** (**Perf Wave 7**: read 1 named row instead of hydrating 2,000 — **Long List first-mark rows `2,035 → 33 [-98.4%]`, SQLite steps `42,594 → 549 [-98.7%]`!!**), **`#11347`** (**Event-Turn Perf**: evaluate only rows whose event a change can cause!), **`#11704`** (**Embedding `12.4` Perf**: reuse page plan & instance lookup — 20-card same-space opening rows **`196 → 134 [-31.6%]`**, wire bytes **`50.7 → 27.9 KB [-44.9%]`**, CPU `21.0 → 17.6 ms`), **`#11695`** (**Perf Wave 8 — INSTANT CLICKS `28/59 → 40/59` (`68%` instant)**), **`#11692`** (**Perf Wave 8 — ZERO-BREACH WIRE DEDUP: press wire bytes `992 → 719 KB (−27.5%)`, reload wire bytes `5.49 → 4.70 MB (−14.5%)`!!**), **`#11649`** (**Berni Q18 — PER-DELIVERY WEBSOCKET DEFLATE**: independent compression for large browser deliveries on top of `#11692` structural dedup!), **`#11728`** (**Perf Wave 9B — INSTANT CLICKS `40/59 → 49/59` (`83%` INSTANT!!)**: Shared Note `Resolve`/`Reopen`, Battleship `A1`/`Reset Game`/`Ready!`, Counter List `Star`/`Unstar`, Long List `Mark 1.3` single & 10-visitor; median newly-local shown time `99.8 → 16.6 ms`!), **`#11729`** (**Perf Wave 9A — `−32.5%` RELOAD SQLite ROWS ACROSS 27/27 PAGES (`3,074 → 2,075`), SQLite steps `71,689 → 61,996 (−13.5%)`!!**), **`#11491`** (**History List Perf**: list space history without reading batches — **`3,015 → 2` SQLite rows (`−99.93%`)**!!), **`#11743`** (**Perf Wave 10 — `49/59 → 51/59 (86.4%)` INSTANT CLICKS + Battleship Reset `112 → 13` SQLite rows (`−88.4%`), 59-press rows `1,382 → 1,283`, steps `51,984 → 46,840`!!**), **`#11747`** (**Perf Wave 11A — `51/59 → 57/59 (96.6%!!)` INSTANT CLICKS: `bar-42` 4 presses + `cuttings` 2 presses all local!!**), **`#11748`** (**Perf Wave 11B — Topics press SQLite steps `2,780 → 635 (−77.2%)`, Topics reload steps `4,727 → 2,269 (−52.0%)`, total 59-press steps `51,984 → 43,217 (−16.9%)`!!**), **`#11395`** (**Pure-Function Call Memoization — `10.21×` speedup per paint!!**), **`#11459`** (**Create/Call Press Perf — `−39.2%` press SQLite reads!** Load only the instances a press touches!), **`#11756`** (**Perf Wave 12 — Warm Reload SQLite Rows `1,831 → 1,440 (−21.4%, −85.2% cumulative!)`, 59-press rows `1,277 → 1,183 (−84.9% cumulative!)`, `many-spaces` presses `−39%` to `−57%`!!**), **`#11776`** (**PERF WAVE 13 — `59 / 59 (100.0%!!)` INSTANT CLICKS LIVE ON `main`!!** Long List Mark 10-visitor SQLite rows **`73 → 16 (−78.1%)`**, SQLite steps **`2,415 → 493 (−79.6%)`**, 59-press rows **`~1,106 (−85.9% cumulative!)`**!!), **`#11789`** (**PERF WAVE 14 — WARM RELOAD SQLITE ROWS `1,441 → 401 (−72.2%!! −95.9% CUMULATIVE vs 9,713!!)` & reuse committed outgoing call routes LIVE ON `main`!!**), **`#11822`** (**PERF WAVE 15 — 59-PRESS SQLITE ROWS `1,291 → 611 (−52.7%!! −92.2% CUMULATIVE!!)`, COLD OPEN `4,708 → 3,845 (−18.3%)`, COMBINED WARM+PRESS `1,012` (`−94.2%` CUMULATIVE = 17.4× FEWER ROWS!!) & tightened browser/FabriChat work limits LIVE ON `main`!!**), **`#11214`** (**Indexed Filter Lookups Perf** — test only rows of a list a filter can keep LIVE ON `main`!!), **`#11388`** (**Pass Only Used Values Perf** — smaller view function arm captures!), **`#11506`** (let saves go on while a slow view is read once!), **`#11711`** (stable instance reads across card traversal orders — fixes intermittent card-growth flake & lowers work limits `hit 4→3`, `note 4→3`, `add 6→4`!).
>   - *Core Language, Testing & Showcase:* **`#11343`**, **`#11236`**, **`#11281`**, **`#11542`** (FabriChat), **`#11432`**, **`#11468`**, **`#11374`**, **`#11474`**, **`#11477`**, **`#11456`**, **`#11243`** (+`#11470`+`#11480`), **`#11301`** (+`#11187`), **`#11481`**, **`#11322`**, **`#11311`**, **`#11453`**, **`#11192`**, **`#11492`**, **`#11318`**, **`#11325`**, **`#11443`**, **`#11251`**, **`#11254`**, **`#11140`** (Q5), **`#11242`**, **`#11371`**, **`#11298`**, **`#10952`** (Q3), **`#11291`** (Q2), **`#11383`** (Q4), **`#11596`**, **`#11611`**, **`#11614`**, **`#11321`**, **`#11314`**, **`#11405`**, **`#11625`** (parse mail message), **`#11249`** + **`#11280`** + **`#11354`** + **`#11372`** (**Row 18 Stack 4/4 COMPLETE!!** optional pattern references!), **`#11599`** + **`#11610`** (tab list changes + tab value recovery when a press loses its answer!), **`#11317`** (page recovers after limit), **`#11309`** (card line fields), **`#11337`** (model key), **`#11316`** (`aef3512997`, created instances follow save), **`#11300`** (`d79d4e7794`, send dropped row), **`#11734`** (`4922f03617`, remove duplicate `querySelectorAll` in client test DOM), **`#11516`** (`79c0196b44`, send a press on a replaced first screen to its own row — PR #200), **`#11514`** (`ad65769e1d`, end left composition in browser client), **`#11449`** (`4e46040f3d`, lists of optional instance), **`#11410`** (`8623463624`, child reads handler-written field), **`#11489`** (`b2d43f9530`, left-out optional input), **`#11320`** (`9c522c85b0`, press waits for earlier answer), **`#11339`** (`f6460fc01e`, delivery after panic), **`#10985`** (`38dfa8e7eb`, handler reads instance another field points to), **`#11161`** (`62b0e16f05`, show that a once call is finished), **`#11781`** (`ead8cefb71`, UTC midnight ballot flake fix!), **`#11779`** (`6e1aed6771`, Showcase Item 15: listener tone mute), **`#11784`** (`590e00ab05`, Showcase Item 3: profile files), **`#11375`** (`f6cb377453`, bind pattern straight into optional field), **`#11216`** (`ec4683d09e`, Short Catch-Up Perf), **`#11409`** (`e4e3195e77`, root lists on a branch), **`#11234`** (`6b5552117f`, test main page for limited session), **`#11011`** (`4917940d0c`, count and test stored lists of any length), **`#11796`** (`1c1faa59c9`, **`top/4662` Home `resources` Wish** for `cf-calendar`/`cf-unified-inbox`!), **`#11799`** (`1ba1077f57`, **`top/4662` caveated indexed sorted windows**!), **`#11788`** (`142f135e9c`, **Runtime-Layers `9.3b` KEYSTONE** — unlocks `9.4` & `9.11`!), **`#11346`** (`9839672248`, Nested Parts Keep Window Perf), **`#11184`** (`d519053fc9`, send what a button showed when an update overtakes a press), **`#11228`** (`96b2f1c750`, save typed letters when page goes), **`#11386`** (`a3ba960d5e`, open root page when stored value lacks required evidence), **`#11357`** (`c30602d0c6`, read chat with stored pattern references on a branch), **`#11207`** (`ed26fcadd6`, stop runaway agent loops), **`#11063`** (`8e9c879fc9`, keep cross-space `once` rows), **`#11328`** (`Keep a person signed in while their Home is closed` — unlocks `#11332`!), **`#11336`** (`ccee85ceea`, keep a page when a copy button may not hold a value), **`#11282`** (`ed434c2871`, repeated value library function calls), **`#11204`** (`d16b9488ec`, keep list readable when referenced row is removed), **`#11811`** (`28459c0807`, **Runtime-Layers `9.4`**: pass instance references & numeric vectors between spaces!), **`#11332`** (say that a person's Home is closed instead of "Session ended"), **`#11238`** (`e242624742`, store a personal or session field of a list row that has no default), **`#11353`** (`10fb1aa87a`, show in a part what an instance without a page computes), **`#11245`** (open an instance with a link to a personal field), **`#11247`** (let a reader that allows a missing value read a field that becomes optional), **`#11367`** (`545541050e`, run the events of a merge with the loaded space).
> - **Active complete run (`claude/checks-on-github`):** Staging **Batch #104** as soon as W165 (`#11838` Perf Wave 16), W168 (`#11755` `12.5`), W171 (`#11727` `8.2` Part 2), or W169 (`10.4`) finish pushing & go green!
> - **Running (5/5 slots active — `112 GiB` free disk):** **W165** (**`#11838` Perf Wave 16**: reuse decoded collection rows for image loads & page reloads — resolving 1 inline Cubic comment & finishing 27-page `after` benchmark!), **W167** (`#11260` / `#11064`), **W168** (`#11755` Embedding `12.5` sync onto post-`#11664` `main`), **W169** (**Runtime-Layers `10.4` The sidebar shows Home** — running `People` & browser tests!), **W171** (`#11727` `8.2` Part 2 KEYSTONE — `0` unresolved threads, compiling & running targeted Rust tests right now! + `#11737` `8.12`).
> - **Next unlocks right after Batch #104:** **`#11838`** (Perf Wave 16), **`#11755`** (**Embedding `12.5`** — completes single-server Embedding!), **`#11727` (`8.2` Part 2)** → **`#11737` (`8.12`)**, **`10.4`** (*The sidebar shows Home*), and **`1.4`** (*A refused write says why*)!

---

## 1. Open Questions for Berni

Items below involve real trade-offs, spec gaps, or policy calls. Pure wins are merged automatically once self-reviewed, green in CI, and verified through the required complete run. Expand any item for options, user impact, pattern code snippets, and why the spec does not already decide it.

> **Standing pre-launch compatibility policy (Dec 27, Berni):** We do **not** need backwards compatibility for older formats, lockfiles, or spaces pre-launch, **except for the `topics` pattern** — and even for `topics`, an explicit migration is fine if necessary.

### Quick Index

| ID | Topic / PR | Status | Recommendation | Unblocks |
|---|---|---|---|---|
| ~~**Q1**~~ | ~~`#11483` — Nullable-column lookup with private key~~ | **Decided (Yes) & Merged (`7189613415`)** | — | SIDE-551 closed |
| ~~**Q2**~~ | ~~`#11291` — Drop `x`/`y` from `onPointerMove`, keep `fractionX`/`fractionY`~~ | **Decided (Option A) & Merged (`0597ed7838`)** | — | `#11300` unblocked |
| ~~**Q3**~~ | ~~`#10952` — Refusal banner auto-dismisses on new press~~ | **Decided (Option 2) & Merged (`0a2c166b97`)** | — | Clean refusal UX |
| ~~**Q4**~~ | ~~`#11383` — Wished list of records plan shape (no old-lock compat needed)~~ | **Decided (Option A) & Merged (`cf8bf6ae30`)** | — | Wished lists of records fixed |
| ~~**Q5**~~ | ~~`#11140` — Root showing linked instance~~ | **Decided (Option A) & Merged (`b36173a6bb`)** | — | Root linked displays |
| ~~**Q6**~~ | ~~`#11362` — Row passed to another server and returned is no longer own row~~ | **Decided (Option A) & Merged (`dd5eff5bb4`)** | — | Cross-server row safety |
| ~~**Q7**~~ | ~~`#11373` — Browser-cached plan text & server hash probing~~ | **Decided (Option A) & Merged (`0fc8d5d9d6`)** | — | ~71% smaller reloads |
| ~~**Q8**~~ | ~~`#11513` — Daily paid-request limits (5,000 human / 1,000 unattended per space)~~ | **Decided (Option A) & Merged (`b4555488e2`)** | — | Daily paid-request caps live |
| ~~**Q9**~~ | ~~`specs#169` — Direct command stays with stored text~~ | **MERGED by Berni (Dec 31)** | Refresh specs snapshot & drop `SPEC-PENDING` on `#11150` | `8.5` clean |
| ~~**Q10**~~ | ~~Group readers: what does `"me or the team"` mean in a list's readers?~~ | **Decided (Option A, Dec 31)** — static at write time (`rowAuthor \| Group<"team">`) | — | Group labels v2 |
| ~~**Q11**~~ | ~~`specs#173` / `#168` — Agent untrusted text in declared-reader field + drop 1C~~ | **Decided (Option A, Dec 31)** — Yes to both | Close `specs#168` once `specs#173` merges | `specs#173` |
| ~~**Q12**~~ | ~~`#11164` — Hide space position vs per-viewer cursors / compact reconnect diffs~~ | **Measured & Decided (Option A, Dec 31)** — fast-connection compact delta slowed Topics reconnect `26.6 → 48.9 ms`; syncing `#11164` (W125) | — | Closes 2 leaks cleanly |
| ~~**Q13**~~ | ~~Upgrade policy batch (`plan-upgrades.md` Q8, Q10, Q11, Q15; defer Q3–Q7, Q9)~~ | **Decided (Approved, Dec 31)** — check back if Q10/Q15 require heavy tracking machinery | Keep implementations lightweight | Deleted-field recovery, child session state, break warnings |
| ~~**Q14**~~ | ~~Showcase open items (Chrome confirmer, mute control, items 2 & 3)~~ | **Decided (Approved, Dec 31)** | — | Showcase items 2, 3, 15, 29+ |
| ~~**Q15**~~ | ~~63 older open PRs (`< #10898`)~~ | **Decided (Approved, Dec 31)** — closing 52 obsolete PRs (`<= #10531`), keeping 11 + `#11165` & `#11472` untouched for Claude | — | Clean PR queue |
| ~~**Q16**~~ | ~~`#11539` — Deleting a row with a `TrustedActionWrite` field~~ | **Decided (Option A + spec update, Dec 31)** — require declared press & make "deletes are writes" explicit in spec | Unblocks `13.2` + spec clarification | Plan 13 (`13.2`) |
| ~~**Q17**~~ | ~~`#11539` — `runtime/agent-browsing/` custom label/consent rules~~ | **Decided (Option B if end state comes soon & doesn't limit functionality, Dec 31)** | Drop in `8.7`/`8.8` once standing instructions cover functionality | Plan 8 (`8.7`, `8.8`) |
| ~~**Q18**~~ | ~~`#11649` — Per-delivery WebSocket DEFLATE (`-52%` wire bytes) vs Option C structural dedup~~ | **Decided (A fine + C also a major perf win, Dec 31)** — `#11692` (C) already merged; `#11649` (A) synced & green (`105e9a73c0`)! | Combined structural dedup + DEFLATE | Wire bandwidth & CPU |
| **Q19** | **Q13 Follow-Up (`plan-upgrades.md` Q10 & Q15): Heavy tracking machinery vs lightweight warnings** | **OPEN — Needs Berni's call (Dec 31)** | **Option A (Recommended — Lightweight warnings for both)** | Upgrade UX without ~2k–3.5k lines of tracking machinery |

---

### Detailed Expandable Breakdown

<details>
<summary><strong>Q1 — #11483: Refuse storing a nullable-column lookup keyed on a private value into a shared field (SIDE-551, High)</strong></summary>

**Pattern snippet:**
```tsx
type State = {
  tasks: { note?: string | null }[];
  matchedCount: number; // shared with everyone in the space
};

// `key.name` is private (e.g., from a private field or PerUser secret).
// Because `note` is nullable (`string | null`), the engine wraps `key.name` in a
// union before the index lookup and previously dropped its inner label.
const look = handler<{ key: { name: string } }, State>(({ key }, s) => {
  s.matchedCount = s.tasks.filter((t) => t.note === key.name).length;
});
```

- **Option A (Recommended — Merge `#11483`):** Propagate the inner label of every value inside lookup/group keys. Storing `matchedCount` into a shared field without a release is refused — matching how non-nullable columns (`note: string`) already behave on `main`.
  - *User impact:* Existing patterns that accidentally write a private-key lookup result over a nullable column into a shared field will now get a refusal (requiring an explicit release or a private destination field). Prevents any untrusted pattern from exfiltrating private strings via nullable-column equality probes.
- **Option B (Hold / keep current behavior):** Keep allowing nullable-column lookups to drop the inner key label.
  - *User impact:* No existing press breaks, but a high-severity confidentiality leak remains open on `main`.
- **Why the spec does not already settle the merge call:** The CFC spec already forbids dropping inner labels on lookup keys (so `#11483` is a spec-conforming leak fix). It is held only because of the merge rule that any security-only fix that can refuse presses accepted today should get your explicit yes.

</details>

<details>
<summary><strong>Q2 (DECIDED — Option A, Dec 27) — #11291: Remove window coordinates (<code>x</code>, <code>y</code>) from <code>onPointerMove</code> and expose only <code>fractionX</code>/<code>fractionY</code></strong></summary>

> **Decision (Berni, Dec 27):** Approved as suggested (**Option A** — merge `#11291` as written, removing `x`/`y` and keeping `fractionX`/`fractionY`; unblocks `#11300`). Queued for sync and complete run.

**Pattern snippet:**
```tsx
// What #11291 adds (element-relative 0..1 coordinates):
<button
  aria-label="Map"
  onClick={(e) => pin({ x: e.fractionX, y: e.fractionY })}
  onPointerMove={(e) => preview({ x: e.fractionX, y: e.fractionY })}
/>

// What #11291 removes from onPointerMove:
// e.x, e.y (pixel position in the browser window)
```

- **Option A (Merge `#11291` as written — remove `x`/`y`, keep `fractionX`/`fractionY`):**
  - *User impact:* Pattern authors get clean 0–1 element-relative coordinates on `onClick`, `onPointerDown`, `onPointerUp`, and `onPointerMove` (enabling maps, sliders, canvases, color pickers without grids of invisible buttons). Authors can no longer read raw window pixel coordinates `x`/`y` on `onPointerMove`, preventing a pattern from inferring the rendered width (and thus rough length) of a private label on a neighboring button.
- **Option B (Keep `x`/`y` alongside `fractionX`/`fractionY`):**
  - *User impact:* Zero breaking change to any pattern using window coordinates and full pixel-drag ergonomics; leaves the layout-width side channel open.
- **Why the spec does not already answer it:** `docs/development/runtime-layers.md` explicitly treats browser side channels (timing, layout/counters) as open problems (CFC §14.3) rather than hard kernel rules, so stripping `x`/`y` for privacy alone is a product/ergonomics trade-off, not a mandatory spec rule.

</details>

<details>
<summary><strong>Q3 (DECIDED — Option 2, Dec 27) — #10952: Refusal banner fixed at top of window overlaps controls on subsequent presses</strong></summary>

> **Decision (Berni, Dec 27):** Approved as suggested (**Option 2** — automatically clear the refusal banner when a new press begins and count the press). Queued to update `#10952` + `row-assets.test.ts` and merge.

**Context:** `#10952` moves refusal messages from above the document (scrolled out of view on long pages) to a fixed top-of-window overlay with a **Dismiss** button. However, `row-assets.test.ts` (~L3110) fails because if a refusal banner covers part of a reviewed control or its confirmed value, the trusted-UI occlusion check (`runtime-layers.md` check 4: "A press on a control that was covered or invisible gives no record") refuses *every* subsequent press until the user clicks **Dismiss**.

- **Option 1 — Require the user to click Dismiss first:**
  - *User impact:* Refusal stays visible until explicitly acknowledged, so users never miss why an action failed; annoying when the banner sits over a top toolbar button and blocks retries with a confusing second refusal.
- **Option 2 (Recommended) — Automatically clear the banner when a new press begins and count the press:**
  - *User impact:* Smooth UX — a user who sees a refusal and immediately tries another button isn't stuck clicking Dismiss first. Risk: if a rapid double-click happens, the first refusal flashes away quickly (could still log in an accessible live region or only dismiss when the new press targets an uncovered control / after brief dwell).
- **Option 3 — Reserve top layout space (non-overlay bar):**
  - *User impact:* Never occludes any control, so trusted-UI press confirmation always works; causes the whole page content to jump downward when a refusal appears and jump back when dismissed.
- **Why the spec does not already answer it:** The trusted-UI rule only mandates that an *occluded* control cannot produce press evidence (`runtime-layers.md` check 4). It does not prescribe how the shell positions or dismisses its own error chrome.

</details>

<details>
<summary><strong>Q4 (DECIDED — Option A + Pre-Launch No-Back-Compat Policy, Dec 27) — #11383: Wished list of records changes compiled plan shape</strong></summary>

> **Decision (Berni, Dec 27):** Approved (**Option A** — merge `#11383` now). Standing pre-launch policy: backwards compatibility is **not** required except for the `topics` pattern (and even there a migration is fine if necessary). Queued for sync, lock update where needed, and merge.

**Pattern snippet:**
```tsx
// Previously broken on main (`isUnavailable` was always true across 11 tested patterns)
// because records were matched by positional field index instead of field name:
type State = {
  tags: Wish<{ text: string }[], "home", "tags">;
};
```

- **Option A — Merge `#11383` now (require <code>--update-lock</code> on affected patterns like FabriChat's manager):**
  - *User impact:* Immediately fixes wished lists of records (matching `DATA-34` by field name, just like `InstanceRef`). Already-installed spaces keep running and automatic followers upgrade smoothly. Downside until owners run `--update-lock`: branches with older saves cannot merge, the shell cannot create a room from an unpublished pattern with an old lock, and `#11237` (server recompile) would not replace the plan.
- **Option B — First teach the compiler to accept the older stored lockfile format for wished lists of records:**
  - *User impact:* Zero lockfile disruption for existing unpublished patterns or branches; unknown engineering scope and delays fixing wished lists of records (plus delays re-checking `includes` on wished lists).
- **Why the spec does not already answer it:** `DATA-34` specifies field-name matching for record interfaces, so the new behavior is clearly what the spec wants; the trade-off is strictly rollout/lockfile compatibility during the pre-launch transition.

</details>

<details>
<summary><strong>Q5 (DECIDED — Option A, Dec 27) — #11140: Root page showing values of another instance</strong></summary>

> **Decision (Berni, Dec 27):** Approved (**Option A** — merge `#11140`; `#11348` compose-once is already merged on `main`, and the 1 narrow unused UI corner case is accepted for follow-up). Queued for sync & complete run.

**Pattern snippet:**
```tsx
// A space root (e.g., Home or a workspace dashboard) displaying a field from a
// linked child instance:
export default pattern<State>((s) => (
  <div>
    {s.pinnedCard ? <p>{s.pinnedCard.title}</p> : <p>None</p>}
    <button onClick={() => selectNext()}>Next</button>
  </div>
));
```

`#11140` passed its earlier complete run (`51882785457` + follow-up repair `e38f1af64d` for `CLIENT-25` busy handling).
1. **Worst-case update latency (previously 2.3 s at 16,384 reference paths / 151 linked instances): RESOLVED on `main`!** `#11348` (`1dc1d7c208`, compose-once) is ALREADY merged on `main`, eliminating the exponential recomposition.
2. **Only remaining question — one narrow unused UI corner case waits for the server (corrected Dec 26 by `#11140`'s session):** Stored values wait for the server on both `main` and `#11140`, and tab-only values show at once on both. The ONLY difference is a section that opens for a tab-only value on a main page that shows (or has a slot for) another instance — it opens at once on `main` and after the server's answer on `#11140` (**no pattern in the repository has this case**).
   - *Option A (Recommended — Accept for `#11140`, restore in `show-changes-at-once` follow-up):* Unblocks cross-instance root displays immediately with zero regression on any repo pattern.
   - *Option B (Require that edge case to stay instant before merging `#11140`):* Delays `#11140` while designing client-side linked-slot prediction for that corner case.
- **Why the spec does not already answer it:** Correctness is fully specified (`DATA-34` / cross-instance projection); this is a narrow UX sequencing choice.

</details>

<details>
<summary><strong>Q6 (DECIDED — Option A, Dec 27) — #11362: A row passed to another server and returned is no longer treated as the page's own row</strong></summary>

> **Decision (Berni, Dec 27):** Approved (**Option A** — merge `#11362` as a pure safety win; `topics` unaffected). Queued for sync & complete run.

**Pattern snippet:**
```tsx
// Page passes one of its own list rows to a card on Server B, and Server B
// echoes that row handle back. Should the page still trust it as a local row
// owned by the page's store?
const echoed = remoteCard.echoRow({ item: s.items[0] });
```

- **Option A (Recommended — Merge `#11362` as a pure safety win; `topics` does not round-trip own rows across servers, and pre-launch back-compat is not required):**
  - *User impact:* Prevents a remote server from forging a row identifier that looks like a local row of the caller's space. Under the Dec 27 pre-launch compatibility policy, no legacy pattern needs cross-server own-row round-tripping preserved.
- **Option B (Allow cross-server round-tripped row handles if verified cryptographically or scoped):**
  - *User impact:* Preserves round-trip handle identity across federated servers if a future pattern needs it.
- **Why the spec does not already answer it:** `docs/development/runtime-layers.md` states infrastructure never treats another server as *less trusted* for label decisions, while row-identity provenance across federation boundaries is not yet spelled out as a required feature.

</details>

<details>
<summary><strong>Q7 (DECIDED — Option A, Dec 27) — #11373: Browser caches compiled plans by hash across page openings (71% less load payload)</strong></summary>

> **Decision (Berni, Dec 27):** Approved (**Option A** — read browser part carefully during independent `cf-review`, then sync & merge `#11373` for ~71% smaller repeat page loads). Queued for review, sync & complete run.

**Context:** On measured pages, 251 KB of 354 KB (71% of initial load bytes) is resending immutable compiled plans on every opening (134 ms at 15 Mbit/s). `#11373` caches plans in browser storage and sends up to 64 cached hashes on `open` (tag 17) so the server skips resending them.

- **Option A — Accept the two storage/metadata trade-offs and merge `#11373` (after reading browser part):**
  - *User impact:* Major speedup on repeat page loads (cutting up to ~70% of wire bytes). Remaining trade-offs: (1) private pattern plan text persists in browser storage on the user's device, (2) a malicious/false server can learn which plan hashes the browser already holds for that origin/space. *(The older-build cache retention note is retired under the Dec 27 pre-launch no-back-compat policy.)*
- **Option B — Scope cache to public/system plans only, or encrypt/evict aggressively:**
  - *User impact:* Avoids persisting private plan text on disk and narrows hash probing; loses part of the speedup for private patterns and adds complexity.
- **Why the spec does not already answer it:** Browser-side client caching and offline device-storage threat models sit outside the CFC runtime kernel spec.

</details>

<details>
<summary><strong>Q8 (DECIDED — Option A: 5,000 / 1,000, Dec 27) — #11513: Daily paid-request limits per space</strong></summary>

> **Decision (Berni, Dec 27):** Approved (**Option A** — 5,000/day user-initiated and 1,000/day unattended / chains > 32 hops per space). Queued to finish `#11513`, pass CI/review, and merge.

**Pattern snippet:**
```tsx
// A space's rules or agents calling paid services (LLMs, agent runs, or
// `paid: true` entries in server.json):
const summarize = rule(s.messages, () => llm.generate({ prompt: ... }));
```

- **Option A — Confirm 5,000/day (user-initiated) and 1,000/day (unattended / chains > 32 hops) per space:**
  - *User impact:* Prevents runaway background rules/agents from burning unbounded API spend while giving active teams plenty of headroom; spaces hitting the cap get an explicit stated-limit refusal (`runtime-layers.md` check 9).
- **Option B — Pick different defaults (e.g., lower unattended cap like 100–200/day, or configurable per deployment):**
  - *User impact:* Tighter cost protection vs risk of surprising legitimate background automations.
- **Why the spec does not already answer it:** `runtime-layers.md` allows stated operational cost limits, but the numeric budget is a product/operations choice.

</details>

<details>
<summary><strong>Q9 (APPROVED — Ready for Berni to merge in <code>commonfabric/specs</code>) — specs#169: Direct user command stays valid alongside stored text</strong></summary>

> **Decision (Berni, Dec 27):** Approved (**Merge `specs#169`**). Because only Berni merges in `commonfabric/specs`, please click Merge on `commonfabric/specs#169` whenever convenient — we will then drop the `SPEC-PENDING` marker on `#11150`.

**Pattern snippet:**
```tsx
// User clicks a button ("Ask assistant to reply") or types a command into an
// agent prompt that also reads stored messages:
<button onClick={() => agent.act({ command: "Send summary to Alice" })} />
```

- **Option A (Recommended — Merge `specs#169`):** Formalizes that a direct command from a person remains valid evidence even when combined with stored text, allowing `#11150` (change 8.5) to drop its `SPEC-PENDING` marker.
  - *User impact:* Enables useful interactive agent buttons and command workflows without false refusals when the agent also inspects space data.
- **Option B (Revise `specs#169`):** Keep `#11150` under `SPEC-PENDING` until wording changes.
- **Why the spec does not already answer it:** `specs#169` *is* the spec PR; only Berni merges in `commonfabric/specs`.

</details>

<details>
<summary><strong>Q10 — Group labels v2: What does <code>"me or the team"</code> mean in a list's readers?</strong></summary>

**Pattern snippet:**
```tsx
// "me" alone is already decided (= the current user / author of the row).
// What should a union like "me or the team" mean on a list field?
type State = {
  notes: {
    body: Confidential<string, CurrentPrincipal | Group<"team">>;
  }[];
};
```

- **Option A — Static at write time (`rowAuthor | Group<"team">`):** The row's author keeps read access forever even if they leave `"team"`, plus whoever is currently in `"team"` can read it.
  - *User impact:* Matches intuitive "my own drafts + shared with team" semantics; leaving the team doesn't lock you out of rows you wrote (consistent with your Dec 25 ruling that Dan keeps copies in Home).
- **Option B — Dynamic viewer check (`currentViewer` if they match owner OR member of `"team"`):** Effectively identical for the author unless `"me"` means "whoever opens the page" (which would make every row readable by everyone — clearly not intended).
- **Option C — Group membership revokes everything including own rows (`Group<"team">` only when leaving):**
  - *User impact:* Stricter offboarding, but surprises users who wrote personal rows.
- **Why the spec does not already answer it:** `specs#174` adds the group atom, while combined `CurrentPrincipal | Group` reader shorthand in pattern lists is still being finalized in Specification G.

</details>

<details>
<summary><strong>Q11 — specs#173 &amp; specs#168: Untrusted agent text in declared-reader fields + close specs#168</strong></summary>

**Pattern snippet:**
```tsx
// An agent produces text marked as possibly containing untrusted instructions
// (e.g., summarizing external emails) and writes it into a field whose readers
// are declared (`readers: [Alice]`):
type State = {
  inboxSummary: Confidential<string, "alice">;
};
```

- **Option A (Recommended — Yes to Q13 & Q14 in `plan-upgrades.md`):** Allow agent text marked as possibly containing instructions to be stored in a field with declared readers while keeping the taint/instruction mark (worked example 13.11.3), and close superseded `specs#168` once `specs#173` merges. *(Note: `specs#173` also needs the §8.12.5 adjustment from your Dec 25 "Dan keeps the copy" ruling so spaces aren't added to every declared label.)*
  - *User impact:* Agents can save summaries/drafts into private user fields without hitting spurious write refusals, while downstream checks still know the text carries untrusted instructions.
- **Option B — Refuse storing untrusted-instruction text in declared-reader fields:**
  - *User impact:* Blocks common personal-assistant workflows (summarizing web/mail into private notes).
- **Why the spec does not already answer it:** `specs#173` is the pending spec PR defining this exact rule; only Berni merges `commonfabric/specs`.

</details>

<details>
<summary><strong>Q12 — #11164: Stop telling clients a space's commit position (fixes 2 leaks, slower reconnects on slow networks)</strong></summary>

**Context:** On `main`, clients receive two empty updates when something changes that they cannot read (letting them count hidden edits). `#11164` hides space positions from clients, closing both leaks, at the cost of resending more state on reconnect: with 2,500 rows, reconnect time grows from `2.4s -> 12.2s` at 50 KB/s, `3.0s -> 27.9s` at 20 KB/s, and `7.5s -> 107s` at 5 KB/s. Also affects `common-cluster` (William Kelly & `mpsalisbury`).

- **Option A (Recommended — Approve `#11164` once tests pass & slow links don't time out, and ping William Kelly / `mpsalisbury`):**
  - *User impact:* Closes the hidden-change counting leak cleanly; normal broadband reconnects remain fast, while very slow (5–20 KB/s) reconnects on large spaces take noticeably longer.
- **Option B — Hold `#11164` until per-viewer cursors / compact reconnect diffs exist:**
  - *User impact:* Keeps reconnects fast on 2G/5 KB/s links, leaves the empty-update leak open in the meantime.
- **Why the spec does not already answer it:** Hiding unauthorized mutation counts is a privacy win, but the network-bandwidth regression on slow connections is a practical trade-off (`plan-upgrades.md` Q18).

</details>

<details>
<summary><strong>Q13 — Upgrade policy questions (<code>plan-upgrades.md</code> — simplified by Dec 27 no-back-compat policy)</strong></summary>

- **Deferred until launch under Dec 27 policy (no back-compat needed except `topics`, where migration is fine):**
  - **Q3–Q5 (Background conversion of old formats):** Defer until we actually launch and need to retire live user data formats.
  - **Q6–Q7 (Blind dry-runs on hidden user data) & Q9 (Watershed auto-rollback design):** Defer until launch; `topics` can migrate explicitly if needed.
- **Remaining 4 calls (all recommended Yes):**
  - **Q8 (Docs):** Add one line about plan comparison to the CI checks list in `AGENTS.md`.
  - **Q10 (Deleted-field 1-day recovery window):** If an author removes a field/embedded pattern and restores it unchanged within ~1 day, restore old values *unless* someone new could see them; otherwise start empty and notify on save. *Impact:* Protects authors from accidental field deletion without introducing a confidentiality leak.
  - **Q11 (`claude/child-session-state-66b773`):** Open PR for session values in embedded patterns once tested and reviewed.
  - **Q15 (Updates that break connected patterns):** Allow saving an update that breaks a connected pattern; warn the author which patterns are affected, and fail their calls visibly rather than silently or blocking the save. *Impact:* Keeps authors unblocked while making breakages obvious instead of mysterious.

</details>

<details>
<summary><strong>Q14 — Showcase open items (3 small calls from <code>plan-showcase.md</code>)</strong></summary>

1. **Items 2 & 3 (new-field buttons & stored file with reader profile):** Let our Codex workers verify on `main` and close/port rather than waiting on old Claude sessions. *(Recommended: Yes)*
2. **Chrome confirmation of UI work:** Use a second independent agent session with the *Confirm* checklists (or Berni), never the builder agent itself. *(Recommended: Yes)*
3. **Item 15 (Muting pattern audio):** Who can mute a sound a pattern plays, and where? *(Recommended: the listener, at the control itself, remembered per person.)*

</details>

<details>
<summary><strong>Q15 — 63 Older Open PRs (&lt; #10898)</strong></summary>

Full 63-row table is maintained in `handover/DECISIONS.md` on `codex/runtime-features-plan`:
- **Keep / inspect (11 PRs):** `#10846`, `#10814`, `#10777`, `#10767`, `#10764` (CFC kernel proofs/Lean/Aeneas), plus `#10808`, `#10804`, `#10794`, `#10793`, `#10646`, `#10570` (check if still needed or superseded).
- **Propose batch close (52 PRs):** Pre-compiled-row legacy TS runner/memory/M0 benchmark prototypes (`#3861` through `#10531`). *None will be closed until you say yes.*

</details>

<details>
<summary><strong>Q16 — #11539 (Plan 13): Should deleting a row with a <code>TrustedActionWrite</code> field require the declared press?</strong></summary>

**Pattern snippet:**
```tsx
type State = {
  // Each row carries an approval/trusted-action field that requires a real
  // user press (TrustedActionWrite) to write:
  approvals: {
    id: string;
    approvedBy: TrustedActionWrite<string, "Confirm Approval">;
  }[];
};

// If a handler deletes a row from `s.approvals` without that press:
const clearOld = handler<{}, State>((_, s) => {
  s.approvals.splice(0, 1);
});
```

- **Option A (Assumed in plan `13.2` — Require the declared press to delete the row):**
  - *User impact:* Prevents an untrusted handler from silently erasing a trusted-action record (e.g., wiping out an approval or audit row) without the user pressing the declared control. Compiler reports the requirement early. Downside: cleanup/pruning handlers cannot delete rows containing a `TrustedActionWrite` field unless triggered by that control.
- **Option B (Treat row deletion as an ordinary write):**
  - *User impact:* Any space writer (or handler with ordinary write access) can delete/archive rows cleanly; however, erasing an existing `TrustedActionWrite` value is no longer gated by the trusted control.
- **Why the spec does not already answer it:** `runtime-layers.md` check 3 says the kernel checks field-declared writers and evidence on each stored write, but does not specify whether deleting a whole row counts as writing its `TrustedActionWrite` field.

</details>

<details>
<summary><strong>Q17 — #11539 (Plan 8): When should <code>runtime/agent-browsing/</code>'s custom label &amp; consent rules be retired?</strong></summary>

**Context:** `runtime/agent-browsing/` has its own custom label and consent rules from a 2026-12-21 design approved before `docs/development/runtime-layers.md` (`#11111`), which states edges must not invent their own label rules and only the kernel + standing instructions decide.

- **Option A (Assumed in plan 8 — Keep them until BOTH `8.7` and `8.8` have landed):**
  - *User impact:* Safer transitional bridge while standing instructions (`8.8`) are still being built; keeps duplicate edge-layer rules temporarily in place during `8.7`.
- **Option B (Remove them directly with `8.7`, letting the kernel and standing instructions decide):**
  - *User impact:* Aligns `runtime/agent-browsing/` with `#11111` one step earlier with less temporary glue code, assuming `8.7` + existing standing-instruction coverage is sufficient for agent browsing flows.
- **Why the spec does not already answer it:** `#11111` makes the end state clear (edges never add custom label rules); the open question is purely transition timing between `8.7` and `8.8`.

</details>

<details>
<summary><strong>Q18 — #11649: Per-delivery WebSocket DEFLATE (<code>-52%</code> press &amp; reload wire bytes) vs TLS BREACH length-oracle side channel</strong></summary>

**Context:** `#11649` (green in CI, 0 unanswered comments) adds an opt-in `cf-row-v1.deflate` WebSocket subprotocol that compresses each single authorized delivery `>= 4 KiB` independently with zlib level 1 (no shared dictionary across frames, viewers, or sessions; requests & credentials stay plain). Across the 27-page suite it cuts first opens **-48.1%** (`9.87 → 5.13 MB`), reloads **-52.0%** (`5.48 → 2.63 MB`), presses **-52.3%** (`992 → 473 KB`), Battleship Ready **`97.1 → 18.8 KB`**, Bar 42 4 presses **`293.6 → 60.3 KB`**, and Line 4 selections **`66.5/55.6 → 16.7/15.4 KB`**.

**Security trade-off (classic single-frame BREACH):** Even with independent per-frame compression (no cross-frame dictionary), if a *single* view delivery `>= 4 KiB` renders both a viewer-readable secret (e.g., a private note or token) and attacker-controlled text (e.g., another member's chat message or shared list entry in the same space), a passive/active TLS network observer measuring encrypted frame lengths can mount a classic BREACH byte-at-a-time oracle by injecting candidate guesses into the attacker-controlled text.

- **Option A — Merge `#11649` as-is (accept classic TLS-observer BREACH on mixed-label deliveries, matching standard HTTPS/HTTP2 gzip):**
  - *User impact:* Immediate **-52% wire bandwidth** on reloads and presses (huge win on mobile/high-latency links). Leaves single-delivery TLS-length BREACH open when a page mixes secrets and attacker-controlled text in one delivery.
- **Option B — Gate compression on label homogeneity or compress only structural/template sections (not mixed-label values):**
  - *User impact:* Keeps most of the wire-byte savings on repeated placement/update frames without letting attacker text compress against differently-labeled private values; adds framing/protocol complexity and requires follow-up work on `#11649`.
- **Option C (Recommended if we want zero BREACH surface) — Hold `#11649` and eliminate the 240 repeated placement/update structures structurally (ID interning / template delta encoding) without general DEFLATE:**
  - *User impact:* Shrinks Battleship Ready (`91 KB` of 240 placements + 240 updates), Bar 42, and Line 4 directly at the protocol level with zero compression side channel and lower server CPU (no zlib work on loopback, where `#11649` added ~10–15 ms on Battleship Ready).
- **Why the spec does not already answer it:** `docs/development/runtime-layers.md` classifies browser/network length and timing side channels as open problems (CFC §14.3) rather than hard kernel rules, so accepting vs avoiding single-frame TLS compression is a product/security trade-off.

</details>

<details>
<summary><strong>Q19 (OPEN) — Q13 Follow-Up: <code>plan-upgrades.md</code> Q10 (1-day deleted-field recovery) &amp; Q15 (breaking-call warnings) exceed the lightweight-machinery guardrail</strong></summary>

**Context (W123 assessment against `a5a44ae7dc`):** You asked us to come back if Q10 or Q15 required a lot of extra tracking machinery. Both full versions do:
1. **Q10 (1-day deleted-field recovery):** Today the compiler permanently retires removed field numbers (`runtime/core/compiler/src/lock.rs`), and the store trims retired history/blobs by existing pins. Supporting 24-hour automatic value restoration without leaking across membership changes requires **~700–1,500 lines** of durable removal records, expiry/retention pins for values/references/child partitions, unchanged-declaration matching, atomic restore to fresh field numbers, and historical reader-membership evidence (identical labels alone miss membership changes).
2. **Q15 (Complete warnings for breaking connected patterns):** `XSPACE-37` already allows some mismatched argument names, warns at preview/save, and returns `plan-changed` at call time, while `store/src/instances/upgrade.rs::visit` only walks local retained bindings (it cannot enumerate callers holding references in arbitrary rows, other spaces, or other servers, and pending calls in `store/src/calls.rs` vanish on settlement). Full warnings require **~1,000–2,000+ lines** plus a new cross-server incoming-reference registration/expiry/visibility protocol.

- **Option A (Recommended — Lightweight version for both):**
  - *Q10:* Warn at preview and save that removing a field drops its values and re-adding starts from defaults (no automatic 24-hour recovery machinery).
  - *Q15:* Limit save-time breaking-call warnings to known same-space verb bindings, report other mismatches visibly at call time (`plan-changed`), and retain all evidence/role/stored-data checks.
  - *User impact:* Clear save-time warnings with zero hidden cross-server tracking or retention state; accidental field removal relies on space history/undo rather than automatic 24-hour re-hydration.
- **Option B (Build the full machinery for Q10 and/or Q15):**
  - *User impact:* Automatic 24-hour field restoration and/or cross-space/server caller impact warnings, at the cost of ~2,000–3,500 lines of new retention and reference-registration state.
- **Why the spec does not already answer it:** Safety invariants (no silent leak on restore, visible `plan-changed` failure on broken calls) are settled; this is purely a complexity-vs-ergonomics trade-off on upgrade tooling.

</details>

---

## 2. Current Benchmark Stats & Recent Improvements

> **Goals:** Page load `< 300 ms` · In-pattern clicks **instant (a few frames, `local: true`)** · Minimal server rows read (`rows` is the primary hardware-independent signal).

### 2.1 Fresh 27-Page `bench-pages` Baseline on `main` (`10fb1aa87a` — Post-Wave 15 `#11822`, `#11789`, `#11214`, `#11346`, `#11216`, `#11649`, Jan 2 2027!)

> **HISTORIC MILESTONE (`1,012` COMBINED WARM+PRESS ROWS `−94.2%` CUMULATIVE [17.4× FEWER ROWS!!] + `59 / 59` 100% INSTANT CLICKS!!):** **All `59 / 59 (100.0% — 300/300 trials)` clicks are `local: true` (median `18.3 ms`, p95 `36.2 ms`, server `16.1 ms`!!) · Warm Reload SQLite rows `9,713 → 1,441 → 401 (−95.9% CUMULATIVE!!)` & steps `23,369` · 59-Press SQLite rows `7,854 → 1,291 → 611 (−52.7% in Wave 15, −92.2% CUMULATIVE!!)` & steps `25,047 (−13.5%)` · Cold Open rows `5,995 → 4,708 → 3,845 (−18.3% in Wave 15, −35.9% vs W131!!)` LIVE ON `main`!!**
>
> | Phase (`10fb1aa87a` / Wave 15 `#11822`, 27 pages) | SQLite rows | SQLite read steps | Wire bytes | Median / p95 shown (server med) |
> |---|---:|---:|---:|---|
> | **Cold open** | **`3,845`** *(−18.3% vs W14; **−35.9%** vs W131!)* | **`147,839`** | **`5.12 MB`** *(−44.6%)* | **`137.8 / 506.8 ms`** (`117.3 ms`) |
> | **Warm reload** | **`401`** *(**−95.9%** vs `9,713`!)* | **`23,369`** *(−52.0%)* | **`2.63 MB`** *(−44.5%)* | **`69.3 / 146.8 ms`** (`26.3 ms`) |
> | **59 Presses** | **`611`** *(**−52.7%** vs W14; **−92.2%** vs `7,854`!)* | **`25,047`** *(−13.5% vs W14)* | **`445.5 KB`** *(−38.4%)* | **`18.3 / 36.2 ms`** (`16.1 ms`, **`59/59` local!!**) |
>
> - **Local instant actions (`local: true`):** `25 / 59` → `28 / 59` → `40 / 59` (`#11695`) → `49 / 59` (`#11728`) → `51 / 59` (`#11743`) → `57 / 59` (`#11747`) → **`59 / 59 (100.0%!! 300/300 trials)`** (`#11776`, verified live through Wave 15 `#11822`!).
> - **Browser WASM:** `748,170` gzip bytes (`300 KB` under `1 MiB` headroom; `#11755` `12.5` trims back to `744,523 B`).
> - **`PerUser` directory indexing (`#11722`):** on **10,001 personal rows with 35 MB nonmatching bodies**, filtered sorted windows read **3 rows / 1 decoded / 0 sorts / 139–140 SQLite steps**, and handler seeks read **3 rows / 1 decoded / 0 sorts / 110–111 SQLite steps**!
> - **Embedding `12.4` 200-space × 100-viewer (`#11632`):** opening rows **1,399,253 → 615 (-99.96%, 2,275×)**, opening **10,042 → 226 ms (44×)**, server CPU/press **1,336 → 28 ms (48×)**!
> - **Directory `5.6` (`#11764` + `#11785` MERGED!):** 10k-row 20-page turns cut **85,000× decoded rows (`170,005 → 2`)** & **2,073× SQLite steps (`8,024,279 → 3,870`)**, passing **16 / 16 timing cells (`<= +10%`)**!
>
> Full reports: [bench-27-pages-w160.md](file:///Users/berni/.gemini/antigravity-cli/brain/41640c1e-79be-4220-9525-1f7277028523/scratch/out/bench-27-pages-w160.md) (Live Wave 15 `#11822`!) · [bench-27-pages-w131.md](file:///Users/berni/.gemini/antigravity-cli/brain/41640c1e-79be-4220-9525-1f7277028523/scratch/out/bench-27-pages-w131.md) · [w105-work/final-report.md](file:///Users/berni/.gemini/antigravity-cli/brain/41640c1e-79be-4220-9525-1f7277028523/scratch/w105-work/final-report.md)

### 2.2 Top Remaining Bottlenecks for Perf Wave 16 (Active in W165 on `codex/perf-wave16`!)

| Priority | Bottleneck | Measured Cost (Post-Wave 15) | Next Lever (Perf Wave 16) |
|---|---|---|---|
| **1** | **First-press cold hydration spikes** | `project-list` (`107` vs `8` med, **`+99`** / `100` hydrated), `battleship A1` (`108` vs `9`, **`+99`**), `budget-tracker Add` (`49` vs `6`, **`+43`**), `topics #1` (`40` vs `16`, **`+24`**) | Avoid full-list shared-image hydration on single-row first presses under `CF_CHECK_LOADS=1` (`codex/perf-wave16`) |
| **2** | **Top 2 remaining warm reloads (`budget-tracker` & `long-list`)** | `budget-tracker` `59` rows / `3,425` steps; `long-list` `32` rows / `1,352` steps (`23%` of all remaining `401` warm reload rows!) | Narrow warm reload projection decodes (`63` total decodes) |
| **3** | **Cold open heavy pages (`3,845` rows / `147,839` steps)** | `battleship` `13,088` steps, `long-list` `11,961` steps, `project-list` `9,819` steps, `line-4-is-bruno`, `two-sleeves` | Index/projection narrowing on initial page hydration |
| **4** | **Browser WASM size (`748 KB` gzip)** | `748,170 B` (headroom `300 KB`) | `#11755` (`12.5`) trims to `744 KB`; shrink further toward `250 KB` after runtime-layers stabilizes |

### 2.3 Recent Improvements Landed on `main` (Dec 25–26)

- **`#11545` (`408b976685`) & `#11549` (`841eaa4545`) & `#11389` (`8e859edb2b`):** Place 2 (`keep-view-results`) cut text-edit SQLite rows at 1,000 edits from **1,027 → 27** (open, -97.4%) and **2,063 → 63** (press, -96.9%); `#11549` trimmed **15,114 gzip bytes** off browser WASM (`653,892 → 638,778` B); `#11389` repaints only changed embedded parts.
- **`#10976` (`7504b8b0ef`), `#11448` (`bb8dfc5398`), `#11266` (`3f09a1ead5`), `#11540` (`9e4f623be3`):** Arrival-order IDs, 10× faster text-index rebuild, saves unblocked during imports, and instant clicks Step 1 (Counter `+ Increment` / `- Decrement` flipped `local: true`!).
- **`#11237` (`dfab1ba0c5`, LIFE-99):** Server automatically recompiles refused/outdated stored plans on space open (passed solo complete run `51971225670`, unblocking the post-`#11237` upgrade chain!).
- **`#11541` (`755e267925`) & `#11512` (`5252810365`):** Reuse validated label/image publication state across subscribers — **`lunch-poll` 10-visitor vote dropped 1,729 → 469 rows (-72.9%)** and eliminated the second known `CF_CHECK_LOADS=1` failure on `main`; `#11512` tracks `rows-of-short-lists` count & `needs.rs` for local clicks.
- **`#11509` (`3837154aeb`):** Copy a loaded list into a page only when the page reads it — **100-page update latency -68% (294.1 → 94.2 ms)** and **RSS -56% (336.2 → 148.6 MiB)** at 10,000 rows!
- **`#11490` (`4e710bed33`, SIDE-528) & `#11398` (`cc30b63b58`, SIDE-332):** New main page loads its lists cleanly (10k-row save 111.0 → 104.5 ms); fixed-text keys cleaned up.
- **`#11538` (`3ec8b9affa`):** Check typed session fields without loading page lists (**20,004 → 10,004 rows/keystroke** at 10,000 messages).
- **`#11534` (`9fbc731ddf`, SIDE-532):** Load selected rows alongside sorted windows (**2,001 → 1 row** cold-open shared-image hydration; 2,001 → 21 with 20 visible rows).
- **`#11400` (`63f0e82768`) & `#11402` (`662a5ac6ec`):** Faster cold space wake (skip reading old save sources and avoid decoding every stored plan via plan-lineage index).
- **`#11511` (`96ae0f0c00`, SIDE-538):** Refuse new plans whose answer receiver can act (WASM shrunk -357 B to 640,325 B).
- **`#11434` (`359b99f234`) & `#11535` (`99936dd98e`) & `#11483` (`7189613415`):** Unstuck Homes with private rows; closed branch-page declared-fields leak and SIDE-551 nullable-key lookup leak.
- **`#11528`:** Added 14 showcase patterns to `patterns/showcase/` and expanded `bench-pages` to 27 pages with automated row/byte/local work tracking.
- **`#11524`:** Compute public-only parts of a page before private parts.
- **`#11457`:** Indexed reads for lists holding records (read only matching rows).
- **`#11465`:** Keep loaded lists across single-row changes instead of reloading.
- **`#11503`:** Lower `includes` as a point read instead of scanning the list.
- **`#11297` (incl. `#11186`, `#11250`):** Non-dependent changes run without blocking on broken/waiting spaces.
- **`#11530`:** Removed the premature 500 ms post-render press-blocking delay (`#11210`) that broke responsive clicks and tests (deferred to layer plan 3.10).

---

## 3. Organized Roadmap & Progress

### Track 1 — Speed & Instant In-Pattern Clicks *(Top Priority)*
*What this track makes possible: Every click inside a pattern updates in 1–2 frames (`local: true`), page loads stay under 0.3 s even on large multi-visitor spaces, and server row reads scale with the rows actually touched rather than total list/space/subscriber size.*

| Item | Status | PR / Branch | What This Makes Possible |
|---|---|---|---|
| Indexed record lookups, kept lists, point-read `includes`, 27-page bench | **Merged** | `#11457`, `#11465`, `#11503`, `#11528` | O(1) lookups on record lists and reliable row-count regression tracking across 27 real patterns |
| Selected row alongside sorted window (SIDE-532) | **Merged (`9fbc731ddf`)** | **`#11534`** | Cold-open hydration: **2,001 -> 1 row** (**21** w/ 20 visible rows; **23** w/ off-window selection; WASM 642,008 B) |
| Skip loading all lists on keystroke (`typed-field-check`) | **Merged (`3ec8b9affa`)** | **`#11538`** | Cuts keystroke row loads in half (**20,004 -> 10,004** at 10k rows; **2,004 -> 1,004** at 1k; **204 -> 104** at 100) |
| Evaluator steps + cheaper style check + repaint changed parts | **Merged (`8e859edb2b`, `77202fd0da`, `9e386120ef`)** | **`#11389`**, **`#11387`**, **`#11393`** | **15–26% fewer instructions** on every button press on the heaviest pages; repaints only changed embedded parts |
| Wake spaces without decoding old sources / every stored plan | **Merged (`63f0e82768`, `662a5ac6ec`)** | **`#11400`, `#11402`** | Cold spaces open much faster without scanning historical save sources or unrelated plans |
| Multi-condition filter via single index | **Merged (`10b48149b9`)** | **`#11519`** | Compound `.filter(a && b)` queries hit one SQLite index: **100 → 1 row (-99%)**, **10,000 → 100 rows (-99%)** |
| Local clicks Steps 1–4 (`show-changes-at-once`) | **ALL 4 STEPS MERGED (`#11512`, `#11540`, `#11557`, `#11597`, `#11604`)** | **`#11512`**, **`#11540`**, **`#11557`**, **`#11597`**, **`#11604`** (`8a707c4643`) | **28 / 59 actions now `local: true` on `main`!** Counter, `habit-tracker`, `budget-tracker`, ticks, choices, add/remove rows, and whole-list edits update immediately in-browser |
| Don't load every card on card-list press + per-user page compute + list sharing | **Merged (`4e710bed33`, `3837154aeb`, `9f0e5467bc`, `f9861dfdc2`)** | **`#11490`**, **`#11509`**, **`#11351`**, **`#11294`** | **`#11509` cuts 100-page latency 68% (294 -> 94 ms) & RSS 56% (336 -> 149 MiB)**; **`#11351` skips unrelated pages**; **`#11294` cuts 100-card `hit` 2,456 -> 31 `rows_read` (-98.7%)** |
| Compose each linked instance once per read (SIDE-553) | **Merged (`1dc1d7c208`)** | **`#11348`** | Eliminates multi-second exponential recomposition on deeply linked pages |
| Skip old text edits on page load / press (`keep-view-results`) | **Merged (`408b976685`)** | **`#11545`** | At 1,000 earlier edits: page open **1,027 → 27 rows (-97.4%)**, press **2,063 → 63 rows (-96.9%)**; open & fresh pages agree on moved marks! |
| Browser WASM size headroom & trim | **`#11548` & `#11549` Merged (`841eaa4545`)** | **`#11548`** (1 MiB ceiling), **`#11549`** (-15.1 KB!) | **`#11549` trimmed 15,114 gzip bytes (`653,892 → 638,778` B)** — faster cold browser loads + zero behavior change; further shrink toward 250 KB target tracked later |
| Faster index rebuilds, append position, single change entry, saves during imports | **Merged (`7504b8b0ef`, `bb8dfc5398`, `3f09a1ead5`, `7ffd7cc2af`, `1b90ccc515`)** | **`#10976`**, **`#11448`**, **`#11266`**, **`#11555`**, **`#11556`** | 10× faster text-index rebuild, 3× faster list appends after edits (637 → 13 pages, -98%), 6-index add 19.9 → 11.6 ms (60k → 10k change records), unblocked saves during imports |
| Structural perf waves 1–5 (multi-visitor fan-out, projection rows, label cache, Battleship/Lunch Poll, Wave 5 input-map & collection count) | **ALL MERGED (`#11541`–`#11646`); Wave 6 in W73!** | **`#11541`**, **`#11408`**, **`#11561`**, **`#11543`**, **`#11618`**, **`#11623`**, **`#11632`**, **`#11645`**, **`#11646`** | **Combined rows `-73.5%` (`17,567 → ~4,657`), median reload `84 → 66.8 ms`, Long List 10-visitor VM `-72%`, Lunch Poll `-98.1%`, Embedding 200×100 `-99.96%` (2,275×)!** |
| Cache immutable plans in browser | **Merged (`0fc8d5d9d6`)** | **`#11373`** | Cuts repeat page-load wire bytes by **-34.7% across 27 pages (`8.39 → 5.48 MB`)**! |

---

### Track 2 — Security & Runtime Layers (`#11111`)
*What this track makes possible: One coherent security model where only labels and declared trusted UI protect people — eliminating ad-hoc refusals that break legitimate patterns while closing real confidentiality and authority leaks in the kernel.*

| Item | Status | PR / Branch | What This Makes Possible |
|---|---|---|---|
| Runtime layers guide & 16 plans; own-server media; copies keep readers; instance addresses; web pictures; nullable-key lookup leak (SIDE-551) | **Merged** | `#11111`, `#11407`, `#11527`, `#11175`, `#11126`, `#11381`, **`#11483`** | Clear architectural contract across all 5 layers; safe media loading; users keep private copies saved to Home after leaving a space; private keys can no longer leak via nullable-column lookups |
| Branch page sees only declared fields of its version | **Merged (`99936dd98e`)** | **`#11535`** (`codex/branch-page-declared-fields`) | Closed branch-page field leak on `main` (complete run `51931727427` passed) |
| Verifier rejects answer handlers that can act (SIDE-538) | **Merged (`96ae0f0c00`)** | **`#11511`** (WASM -357 B) | Ensures answer receivers cannot execute unintended side effects |
| Stricter labels on save & followed-release delete + FOLLOW-24 `COMPARISON=3` | **Merged (`d1b108510a`, `614483d3a4`)** | **`#11226`**, **`#11560`** | Authors can tighten a field's privacy and retroactively protect stored rows and branches |
| Removed member can no longer press (SIDE-443, High) | **Merged (`#11283`, `#11326`, `#11547`)** | **`#11283`**, **`#11326`**, **`#11547`** | Revoking someone from a space immediately cuts off their reads and presses |
| Release removes clause only when all alternatives released (specs#178/179) | **Held for specs commit + Berni notice** | **`#11460`** (`8c871328ea`, WASM 639,882 B) | Brings kernel in sync with merged `specs#178`/`#179` (`1ff59ebb`) and drops `SPEC-PENDING` |
| Withheld field withholds only itself (change 1.5 + SIDE-437 + 1.6) | **Waiting on `top/5046` & `#11531`** | `#11165`, `claude/first-text`, `#11336` | One private field never blanks an entire page, card, or copy button; defaults show cleanly until written |
| Layer plans Steps 0–7 (updated by merged `#11539`) | **35 changes MERGED (`14.5`, `15.8`, `15.7`, `11.2`, `12.7a`, `11.3`, `7.5`, `3.1`, `2.5a`, `12.1`, `12.3`, `12.4`, `16.1`, `16.2`, `11.6a`, `11.5a`, `11.11`, `11.4`, `1.2`, `6.2a`, `13.9`, `5.1`, `10.1`, `6.5`, `1.11`, `11.7`, `10.2`, `5.12`, `4.6`, `12.7b`, `6.7`, `8.11`, `4.1`, `5.2`, `8.5`!!); `8.1` in Batch #33; `6.2b`, `10.3`, `13.1`, `4.2`, `1.3`, `7.1`, `12.7c`, `9.1`, `15.1`+`11.1`, `9.12`, `8.3`, `9.10`, `6.2c` open/active!** | `docs/plans/runtime-layers/*.md` (live on `main`) | Systematically removes every wrong-layer refusal and brings the entire runtime in line with `#11111` |
| Cross-server row (`#11362`), position hiding (`#11164`) | **`#11362` Merged (`dd5eff5bb4`); `#11164` waiting on Q12** | **`#11362`**, `#11164` | Closes cross-server row-handle spoofing and (once Q12 approved) mutation-count leaks |

---

### Track 3 — Zero-Downtime Pattern & Runtime Upgrades
*What this track makes possible: Patterns, Homes, and the server upgrade safely without breaking existing user data, stranding older Homes, or requiring manual migrations.*

| Item | Status | PR / Branch | What This Makes Possible |
|---|---|---|---|
| Homes with private rows take releases again | **Merged (`359b99f234`)** | **`#11434`** | Unstuck pre-Dec-23 Homes and lets future upgrades add indexes/fields to private lists; **unblocks `#11226`!** |
| Server recompiles refused/outdated stored plans (LIFE-99) | **Merged (`dfab1ba0c5`)** | **`#11237`** (passed solo complete run `51971225670`) | Existing spaces keep opening seamlessly when server/verifier versions advance |
| Browser-created Homes auto-update + Proposals CI check | **Merged (`5dada070d1`, `e49c332181`)** | **`#11552`**, **`#11553`** | Browser-created Homes automatically receive updates just like CLI-created Homes |
| `"never-relax"` upgrade guard + save after instance removal | **Next wave (unblocked now that `#11226` merged)** | `#11257`, `claude/save-after-removal` | Authors/owners can forbid runtime updates from loosening labels; deleted instances stop blocking saves |
| Lookup repair & 1-day deleted-field recovery + SHOW-57 recompile | **SHOW-57 `#11554` Merged (`0d9b55919a`); local-only branches held per §3** | **`#11554`**, `claude/rule-of-the-last-version`, `claude/keep-deleted-fields` | Accidental field deletions stay recoverable for ~1 day; existing spaces automatically get **34–65% fewer instructions** (89.4% on 28-row synthetic bench) |
| Card migrations (SIDE-329), LIFE-96 for followed releases, background conversion, blind runs, rollback design | **Planned / Q13** | `plan-upgrades.md` §2 | Complete automated upgrade lifecycle with zero operator data visibility |

---

### Track 4 — Core Language & Runtime Features
*What this track makes possible: Authors can write expressive real-world patterns — optional arguments, named interfaces, returns from any branch, per-tab button state, time/scheduled rules, resilient lists, and safe editors — without hitting compiler or runtime dead ends.*

| Item | Status | PR / Branch | What This Makes Possible |
|---|---|---|---|
| Named-interface inputs, safe view lists, merged part events, `cf-message-input` draft recovery, keyboard collapsible | **Merged** | `#11378`, `#11381`, `#11359`, `#11364`, `#11365`, `#11329`, `#11484`, `#11493`, `#11496`, `#11518`, `#11485`, `#11486`, `#11499` | Cleaner pattern composition, reliable form input & leave/invite flows, accessible UI primitives |
| New compiler plan forms (unblocked now that `#11382` is live!) | **`#11343`, `#11236`, `#11281` Merged (`950505aaf9`); `#11300` waits on Q2** | **`#11343`**, **`#11236`**, **`#11281`**, `#11300` | Handlers can return from any branch, guard list callbacks, and create patterns dynamically without breaking open browser tabs |
| Services by name + shown errors + fixed-text keys (`#11187`/`#11301`/`#11398`); list resilience (`#11204`) | **`#11398`, `#11187`, `#11301` Merged (`bfa2895eae`); `#11204` in W31** | **`#11398`**, **`#11187`**, **`#11301`**, `#11204` | Model/fetch services work cleanly across spaces with upgrade compat; deleting a referenced row no longer breaks lists |
| Part defaults, unsaved-text hints, per-tab button values, editor resilience | **In Progress (W32 & W33); `#11441` in complete run `9bee6531ec`** | `#11443`, `#11321`, `#11144`, `#11192`, `#11453`, **`#11441`**, `#11492` | Embedded parts work smoothly with defaults, per-tab state, and multi-editor typing without page crashes |
| Resolved `#11200` conflicts batch + error messages + load-check repairs + Row 18 stack | **`#11474`, `#11477`, `#11047`, `#11456`, `#11243`, `#11481`, `#11249` (`efd82550e2`) Merged!** Unblocks `#11280`→`#11354`→`#11372` & `#11309`→`#11316`! | **`#11474`**, **`#11477`**, **`#11047`**, **`#11456`**, **`#11243`**, **`#11481`**, **`#11249`** | Cleared core language/diagnostics/load-check backlog; `CF_CHECK_LOADS=1` **100% green on `main` (569/569)**; Row 18 base landed! |
| Rules & time (`once`, scheduled events, reactive cross-instance calls) | **Planned (Wave 3)** | `#11161`, `#11063`, `#11064`, `#11068`, `#11251`, `#11254`, `#11342` | Automated background rules run on schedule and on data changes without waiting for a user to open a page |
| **`top/4662` & `top/4900` approved batch (Berni, Dec 30)** | **Queued next (W97 pre-staged)** | 3 PRs: `SHARE-3` owner invites, Home `resources` Wish provider, `PerUser` directory indexing | Owners can share `owner` invite links; shared spaces wish per-user `"resources"` from Home with zero per-space `connect`; `PerUser` lists use SQLite indexes for handler `RowSeek` & sorted/filtered view windows without hitting the 32 MiB `value-bytes` cliff |
| Remaining language plan steps (`language-and-runtime-features.md` 1, 3, 4, 6–10, 16–18, 20, 22, 25) | **Planned** | Various | Completes the bottom-up pattern language foundation |

---

### Track 5 — Multi-Space, Embedding & Groups
*What this track makes possible: Patterns compose across spaces and embed parts cleanly, and teams manage access through reusable groups instead of manually duplicating member lists.*

| Item | Status | PR / Branch | What This Makes Possible |
|---|---|---|---|
| Broken-space resilience, closed-space recovery, cross-space event sessions, part addresses (12.2), single-session embedding plan (`#11536`) | **Merged** | `#11297`, `#11163`, `#11437`, `#11510`, `#11168`, `#11175`, **`#11536`** | One broken or slow space no longer freezes a page; pages know embedded part addresses; `12-embedding.md` updated for single-session proxying |
| Root shows linked instance value | **Merged (`b36173a6bb`)** | **`#11140`** | Home and space roots surface live data from child instances |
| **Embedding 12.1–12.6 (owned here, Dec 26 ruling)** | **`12.1` (`#11582`), `12.3` (`#11559`+`#11595`), `12.4` (`#11630` + `#11632` 2,275× perf win + `#11640`) ALL MERGED!!** `#11647` (`-20–25%` same-space open) in Batch #8; `12.5` next once same-space matches inline! | `12-embedding.md` (`#11536` merged); order `12.1 -> 12.3 -> 12.4 -> 12.5 -> 12.6` (`12.6` needs `9.6` + settling `CONN-26` event signatures) | Browser keeps `connect-src 'self'` and subscribes to every embedded part over its one session with no cross-space/server branch; `cf-inline-space` deleted; page's server proxies remote-server messages in both directions in `12.6` |
| Groups in labels & space membership (plan 16, ~4,400 lines) | **`16.1` (`#11592`) & `16.2` (`#11593`) MERGED!** | `H/plan-groups.md`, `claude/group-readers-test` | Open a space or private field to a dynamic group; joining/leaving the group updates access automatically |

---

### Track 6 — Agents, Trusted UI & Intention Engine
*What this track makes possible: People can trigger capable agents directly from buttons or commands with clear authority boundaries, automatic revocation when access ends, and registry skills.*

| Item | Status | PR / Branch | What This Makes Possible |
|---|---|---|---|
| Registry skills in Rust harness | **Merged** | `#10967` | Harness models can discover, acquire, and use skills from configured registries |
| Press triggers agent act (8.5) + stable `members()` + limits survive answers & cross-space calls | **Next (Wave 2)** | `#11150`, `#11432`, `#11482`, `#11517` | Buttons can invoke agents directly; agent work stops cleanly when access is revoked and preserves session limits across spaces |
| Harness skills small follow-ups (256 files / 16 MiB, `disable-model-invocation`, `not-found` error) | **Planned** | `PLAN.md` §6 Faults | Popular community skills install reliably with accurate error codes |
| Intention engine (`docs/plans/intention-engine.md` items 2, 4, 7) | **Planned** | Depends on 6.7 & rules/time | Declarative wants/intentions connect user goals to automated pattern/agent execution |
| Paid-request daily caps (`6.2a`) | **Merged (`b4555488e2`)** | **`#11513`** | Prevents runaway unattended LLM/agent spend (5,000/day human, 1,000/day unattended) |

---

### Track 7 — Showcase Gaps, FabriChat Shared Pieces & Quality Sweep
*What this track makes possible: Real multi-user apps (FabriChat, Topics, and the 14 showcase patterns) work end-to-end in the browser without missing gestures, hangs, or silent bugs.*

| Item | Status | PR / Branch | What This Makes Possible |
|---|---|---|---|
| **FabriChat "Shared pieces" & "Attach a piece"** (`PLAN.md` §6.1) | **Merged (`3aa33c9500`)** | **`#11542`** (9 Chrome tests, 602 pattern tests) | Users can attach, share, view, and remove live pieces from Home in an empty FabriChat room! |
| `CF_CHECK_LOADS=1` comparison fixes + hanging `gesture_delivery` test diagnosis | **Planned** | `PLAN.md` §6 Faults | Makes load-check verification trustworthy on `main` and ensures no server rate-limit hang hits users |
| Remaining ~25 showcase gaps (`plan-showcase.md` §2) | **Planned** | Various | Every real-world showcase pattern works cleanly end-to-end |
| Review findings sweep (54 high, 312 medium, 353 low) | **High alongside speed; Med/Low after** | `tmp/row-review/REPORT.md` | Systematically burns down remaining runtime edge cases after speed goals are hit |
