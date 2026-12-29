# Runtime Features Dashboard

> **Last updated:** 2026-12-28 19:53 (UTC-5) · **Tracking branch:** `codex/runtime-features-plan` · **`main` head:** `b4555488e2` (**103 PRs landed!! — ALL 8/8 Berni-approved `labs` Q-PRs merged!**) · **Live on Watershed (`toolshed`):** `755e267925`
>
> **Active Codex workers (`gpt-6.3-astra` `xhigh`, 5 concurrent):**
> - **Landed on `main` (103 PRs!!):**
>   - *Security, Upgrades & Layers:* `#11483` (Q1), `#11434`, `#11535`, `#11511`, **`#11237`** (LIFE-99 recompile), **`#11226`** (`d1b108510a`, stricter labels on upgrades + closes followed-release privacy leak on `main`!), **`#11560`** (`614483d3a4`, **urgent FOLLOW-24 `COMPARISON=3` fix!**), **`#11552`** (`5dada070d1`, browser-created Homes auto-update!), **`#11553`** (`e49c332181`, Proposals rows CI check!), **`#11551`** (`678d825645`, **Runtime-Layers `14.5`**), **`#11558`** (`30feb8ba90`, **Runtime-Layers `15.8`**), **`#11571`** (`f1ab9f0733`, **Runtime-Layers `15.7`**), **`#11572`** (`bcd589fcb2`, **Runtime-Layers `11.2`**), **`#11296`** (`17556b8c80`, **Runtime-Layers `12.7a`: failing part keeps page!**), **`#11576`** (`4556525853`, **Runtime-Layers `11.3`: agents named as writer!**), **`#11573`** (`33910d60fe`, **Runtime-Layers `7.5`: dialog approval is evidence!**), **`#11248`** (`bbff8d3841`, **Runtime-Layers `3.1`: Carry provenance!**), **`#11559`** (`da9f38c25d`, **Embedding `12.3` Step 1: `watchers` readers unknown!**), **`#11582`** (`7842d575fc`, **Embedding `12.1`: press names drawn place — 8/8 complete run + 30/30 lanes — UNBLOCKS EMBEDDING `12.3`!**), **`#11592`** (`c8a4120962`, **Runtime-Layers Groups `16.1`: a label lets nobody into a space!**) + **`#11593`** (`7cb2b42dfa`, **Runtime-Layers Groups `16.2`: servers read group entries!**), **`#11362`** (`dd5eff5bb4`, **Q6 approved: rename rows named by another server!**), **`#11513`** (`b4555488e2`, **Q8 approved: 5,000 human / 1,000 unattended daily paid-request limits!**), **`#11283`** (`efe3aac5ed`), **`#11326`** (`64549ce63b`), & **`#11547`** (`f3acc12e03`, **SIDE-443 parts 1, 2 & 3 + fixes `a_busy_space` `CF_CHECK_LOADS=1` flake on `main`!**), **`#11257`** (`ada2feda09`, updates never relax!), **`#11047`** (`9b9cec162e`, upgrade changes list order cleanly!), **`#11441`** (`14bfcc2652`, event names protected instance with existence label!), `#11548` (1 MiB WASM ceiling).
>   - *Speed & Instant Clicks:* `#11398`, `#11400`, `#11402`, **`#11534`** (2,001→1 row), **`#11538`** (20,004→10,004 rows/keystroke), `#11490`, **`#11509`** (100-page latency -68%, RSS -56%), **`#11351`** (skips unrelated pages), `#11512`, **`#11541`** (`lunch-poll` 10-visitor -72.9%), **`#11540`** (instant clicks Step 1 — Counter `local: true`!), **`#11557`** (`3cfc74017c`, **INSTANT CLICKS STEP 2: draw row edits, summaries & selections before server answers!!**), **`#11597`** (`e67795ce99`, **INSTANT CLICKS STEP 3: timestamped row edits at once + server time reconciliation!!**), **`#11373`** (`0fc8d5d9d6`, **Q7 APPROVED: browser-cached plans — ~71% SMALLER RELOADS across all 27 pages!!**), **`#10976`** (arrival-order IDs — verified direct time-prefixed IDs, 0 extra lookup index!), **`#11448`** (10× faster text-index rebuild), **`#11266`** (saves unblocked during imports), **`#11549`** (**-15.1 KB browser WASM!**), **`#11545`** (**text-edit open 1,027→27 rows, press 2,063→63 rows!**), **`#11389`** (repaint only changed embedded parts!), **`#11348`** (`1dc1d7c208`, SIDE-553 compose-once!), **`#11387`** (`77202fd0da`, cheaper style checks!), **`#11554`** (`0d9b55919a`, SHOW-57 marked recompilation — **34–65% fewer instructions on existing spaces, 89.4% on synthetic 28-row bench!**), **`#11393`** (`9e386120ef`, **15–26% fewer evaluator instructions/press!**), **`#11555`** (`7ffd7cc2af`, **3× faster list appends after edits, 637→13 / 573→12 SQLite pages read, -98%!**), **`#11556`** (`1b90ccc515`, SIDE-513 single change entry — **6-index add 19.9→11.6 ms, 60k→10k change records!**), **`#11294`** (`f9861dfdc2`, **fewer lists per press — -98.7% card reads + fixes disconnected-recipient `CF_CHECK_LOADS` race!**), **`#11408`** (`c9c685a041`, **read only new label records!**), **`#11561`** (`da33f518f8`, **Projection row savings: `long-list` open 334→313, shared edit 10 visitors 714→504 (-29.4%), personal edit 10 visitors 69→32 (-53.6%)!**), **`#11519`** (`10b48149b9`, **-99% multi-field filter row reads: 100→1 / 10,000→100 rows!**), **`#11342`** (`4aaa21766a`, **decode only the rows of the instance that is read!**), **`#11543`** (`49c668834c`, **MEGA-SPEEDUP: 6,153 total rows across 27 pages vs 17,567 original (-65.0%) — all 27 pages improved!!**), **`#11217`** (`d2f11be02b`) + **`#11497`** (`7ba88952c4`) + **`#11494`** (`5a811a5da5`, **full slow-reads stack landed — unblocks `#11479` SIDE-185!**), **`#11295`** (`c4a329bb53`, **SPEED: shared list indexes across patterns of a source!**), **`#11289`** (`528f3b21b9`, **SPEED: short rounds — unblocks `#11347`!**), **`#11602`** (`52f81e75dc`, **W54 PERF WIN #1: read page windows from loaded relations — shared-mark rows 484→284 (-41.3%), 201→1 decoded rows, server time 47.8→23.2 ms!!**), **`#11612`** (`71741ca032`, **W54 PERF WIN #2: share application subscription snapshot — ALL 27 reloads 4,168→3,844 (-7.77%), first-open 10,138→9,465 (-6.64%), median reload 118→96 ms (-18.6%)!!**).
>   - *Core Language, Testing & Showcase:* **`#11343`**, **`#11236`**, **`#11281`** (compiler plan forms), **`#11542`** (`3aa33c9500`, **FabriChat "Shared pieces" & "Attach a piece"!**), **`#11432`** (`3611405a20`, `members()` stable order!), **`#11468`** (`68c2fa3eb0`, client WebKit tests where WebKit is installed!), **`#11374`** (`ced397cf8b`, refuse one branch event & keep space running!), **`#11474`** (`91860291bb`, `once` field diagnostic), **`#11477`** (`1e0b2f15ae`, `fetch` checker diagnostic), **`#11456`** (`c8d1c69206`, button in part calls verb without data!), **`#11243`** (`09d3fb2d1b`, **main page for programs/agents/rules + `#11470` + `#11480`**), **`#11301`** (`bfa2895eae`, **services by name (`#11187`) + shown model-call errors!**), **`#11481`** (`01300bf495`, stored-only load check!), **`#11322`** (`c1e3098b57`, card writes to its page's list!), **`#11311`** (`24d5cdb959`, keep tab's choice off other rows after lost connection!), **`#11453`** (`2a67676b9b`, open page whose private text field has no text yet!), **`#11192`** (`4ce15b6a2d`) & **`#11492`** (`e10904f867`, **editor addresses & composition — 8/8 green complete run `52212911477`!**), **`#11318`** (`ebb8b73788`, show the lists of a tab!), **`#11325`** (`044313ba36`, press reads kept instance!), **`#11443`** (`836be130ff`, compiler/verify updates!), **`#11251`** (`40313ba3d8`, draw made instances!), **`#11254`** (`e08f4a4d33`, rules & time!), **`#11140`** (`b36173a6bb`, **Q5 approved: root showing linked instance!**), **`#11242`** (`e8cce8ab90`, optional parameters & defaults!), **`#11371`** (`cd530f59f8`, open page subscribes again!), **`#11298`** (`3f429fa875`, keep typed text on pattern update!), **`#10952`** (`0a2c166b97`, **Q3 Option 2 approved: in-window refusal banner auto-dismisses on new press!**), **`#11291`** (`0597ed7838`, **Q2 approved: `fractionX`/`fractionY` — unblocks `#11300`!**), **`#11383`** (`cf8bf6ae30`, **Q4 approved: wished list of records by field name!**), **`#11596`** (`67678dbc43`, **W50: save drops bindings used only by a removed instance!**).
> - **In complete run right now:**
>   - **Active (`52411700158`):** **`#11604`** (**INSTANT CLICKS STEP 4: whole-list edits at once!**).
>   - **Queued next (zero-overlap 3-PR super-batch):** **`#11595`** (**EMBEDDING `12.3` — unblocks `12.4`!**) + **`#11615`** (**W57: counter VM steps 871→315, -63.8%!**) + **`#11616`** (**W57: `long-list` 10-visitor 284→75 rows [-73.6%], 64,603→8,974 VM steps [-86.1%], reload 180→159!**).
> - **Running (5 slots):** **W47** (final PR `#11316`), **W50** (final 2 of 6 unopened §5.2/§6 branches — `#11596` merged, `#11599` green), **W56** (**sync 8 ready Runtime-Layers & unblocker PRs: `#11575` `11.5a`, `#11577` `11.6a`, `#11204`, `#11270` `6.2a`, `#11150` `8.5`, `#11321`, `#11405`, `#11314`**), **W58** (**PERF WAVE 4: policy/envelope resend, first-mark promotion, `lunch-poll` visitor metadata, SIDE-426!**), **W59** (**RUNTIME-LAYERS KEYSTONES: `2.1` [The atom `Space`] & `5.1` [A role belongs to a write]!**).
> - **Ready & green for next complete runs (0 open comments!):** **`#11451`** (**`2.5a` fixed! Local `previous deployment` passed in 49s, 27/27 CI!**), **`#11479`** (**SIDE-185 reads!**), **`#11599`** (W50: tab list changes), **`#11300`** (drag/drop row).
> - **Next up as slots open:** **Embedding `12.4` -> `12.5`** (immediately after `#11595` lands!), **Runtime-Layers remaining Steps 1–7 (`#11539`)**.
> - **Plan-fact & perf holds logged:** `9.10` (`gate-a` uses `Export::bind`/`Binding::read`), `15.1+11.1` (marker counts drifted), `13.9` (`#11312`: kernel already permits narrowing export readers), `9.1` (`TwoServers` already shares deployment key), `11.4` (needs specs PR E / `LABEL-92`), `4.1` (`#11426`: >3% 100-author scan perf hold).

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
| **Q9** | `specs#169` — Direct command stays with stored text | **Approved (Dec 27) — ready for Berni to merge in `commonfabric/specs`** | Only Berni merges `specs` | Drops `SPEC-PENDING` on `#11150` |
| **Q10** | Group readers: what does `"me or the team"` mean in a list's readers? | Design open | Define semantics | Group labels v2 |
| **Q11** | `specs#173` / `#168` — Agent untrusted text in declared-reader field + drop 1C | Specs PR open | **Yes to both** | `specs#173`, close `specs#168` |
| **Q12** | `#11164` — Hide space position from clients (slower reconnects on slow links) | Conflicts, needs tests | **Yes** once slow-line check passes | `#11164` (closes 2 timing/count leaks) |
| **Q13** | Upgrade policy batch (`plan-upgrades.md` — **simplified by Dec 27 policy**: back-compat/format-conversion Q3–Q7, Q9 deferred until launch; remaining calls: Q8, Q10, Q11, Q15) | Remaining 4 all recommended Yes | **Defer Q3–Q7/Q9; Yes to Q8/Q10/Q11/Q15** | Deleted-field recovery, child session state, connected-pattern break warnings |
| **Q14** | Showcase open items (Chrome confirmer, mute control, items 2 & 3) | 3 small items | **Yes** to recommendations | Showcase items 2, 3, 15, 29+ |
| **Q15** | 63 older open PRs (`< #10898`) | 11 keep / 52 propose close | Approve batch close of 52 | Clean PR queue (full table in `DECISIONS.md`) |
| **Q16** | `#11539` — Deleting a row with a `TrustedActionWrite` field | Open in plan 13 README | Plan assumes press required (`13.2`) | Plan 13 (`13.2`) |
| **Q17** | `#11539` — `runtime/agent-browsing/` custom label/consent rules | Open in plan 8 README | Plan assumes keep until `8.7`+`8.8` | Plan 8 (`8.7`, `8.8`) |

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

---

## 2. Current Benchmark Stats & Recent Improvements

> **Goals:** Page load `< 300 ms` · In-pattern clicks **instant (a few frames, `local: true`)** · Minimal server rows read (`rows` is the primary hardware-independent signal).

### 2.1 Fresh 27-Page `bench-pages` Baseline on `main` (W54 at `7a06ff3c95`, Dec 28)

> **Milestone:** **27 / 27 page reloads are now under 300 ms** (medians **74–192 ms**; median across all 27 pages **118 ms**, dropping further to **96 ms** with `#11612`!). Combined 27-page rows dropped from **17,567** (`f5e9057905`) → **15,518** (`9e4f623be3`) → **6,153** (`#11543` / W54 baseline, **-65.0%**) → **~5,629** projected after `#11602` (merged) + `#11612` (open, green) (**-68.0% total!**). First opens `< 300 ms`: **12/27**; local presses: **25/59** (rising sharply once `#11557` + `#11597` + `#11604` land!).

All 27 benchmark pages (release build, Apple M5 Max, Chrome, 5 iterations; load = median reload; max press includes 10-visitor cases; raw data in [bench-27-pages-w54.json](file:///Users/berni/.gemini/antigravity-cli/brain/41640c1e-79be-4220-9525-1f7277028523/scratch/out/bench-27-pages-w54.json)):

| Page | Load Rows (was) | Load Bytes | Max Press Rows (was) | Local Presses | Primary Remaining Bottleneck |
|---|---:|---:|---:|:---:|---|
| **long-list** | **180** *(387)* | 81 KB | **484 → 284** *(via `#11602`!)* | 0 / 4 | 10 `collection-length` scans (60k/70k VM steps); first mark promotes relation (2,036 rows); Step 2/4 local clicks |
| **battleship** | **136** *(322)* | 290 KB | **213** *(223)* | 0 / 3 | Reset reads 202 rows; non-local presses (Step 2 `#11557` in complete run!) |
| **lunch-poll** | **141** *(460)* | 148 KB | **68** *(was **1,731**, -96.1%!)* | 4 / 4 | 40 rows of repeated 10-visitor metadata (20 snapshot versions, 10 image + 10 plan pos) |
| **many-spaces** | **163** *(391)* | 95 KB | **52** *(171)* | 0 / 4 | Cross-space event latency |
| **laundry-room** | **150** *(363)* | 433 KB | **34** *(107)* | 2 / 2 | 200–206 ms to settle |
| **cuttings** | **154** *(356)* | 474 KB | **32** *(102)* | 0 / 2 | Large reload (`#11373` cuts ~71%), non-local selection |
| **mikas-shop** | **157** *(370)* | 791 KB | **29** *(99)* | 0 / 2 | 8 cold syncs; large reload (`#11373`) |
| **budget-tracker** | **230** *(416)* | 160 KB | **27** *(35)* | 0 / 2 | Highest reload row count |
| **bar-42** | **159** *(372)* | 559 KB | **27** *(95)* | 0 / 4 | 67–78 KiB per press |
| **shadow-line** | **147** *(347)* | 165 KB | **27** *(96)* | 0 / 2 | Non-local `time` changes (**Step 3 `#11597` in complete run!**) |
| **nine-part-machine** | **144** *(341)* | 156 KB | **26** *(92)* | 2 / 2 | Server confirmation |
| **topics** | **152** *(333)* | 139 KB | **20** *(28)* | 0 / 4 | Non-local navigation (Step 2 `#11557`!) |
| **shared-note** | **147** *(391)* | 160 KB | **17** *(90)* | 2 / 4 | Server-dependent resolve/reopen |
| **line-4-is-bruno** | **163** *(365)* | 1,112 KB | **16** *(51)* | 4 / 4 | First paint now **34 ms** (was ~200 ms); 42 KB view patches + policy |
| **two-sleeves** | **160** *(362)* | 1,196 KB | **16** *(51)* | 0 / 2 | First paint now **44 ms** (was ~125 ms); 36.5 KB policy/envelope vs 3.3 KB view diff |
| **line-4-blank-network** | **162** *(364)* | 434 KB | **16** *(51)* | 2 / 2 | Reload payload (`#11373`) |
| **snowed-at-christmas** | **157** *(359)* | 382 KB | **16** *(51)* | 5 / 5 | Per-session updates |
| **habit-tracker** | **144** *(326)* | 108 KB | **13** *(23)* | 0 / 1 | Cold open, non-local toggle (Step 2 `#11557`!) |
| **project-list** | **136** *(322)* | 146 KB | **13** *(23)* | 2 / 2 | 502 first-open rows |
| **counter** | **136 → 126** *(322)* | 70 KB | **12** *(22)* | **2 / 2** | `text_sites` existence check burns 571/871 VM steps returning 0 rows |
| **do-you-know-anyone-notebook** | **139** *(325)* | 117 KB | **10** *(18)* | 0 / 2 | Cold open, non-local selection |
| *6 zero-press pages* (`oven-2-is-lying`, `nine-assumptions`, `oat-milk-court`, `one-paragraph`, `do-you-know-anyone`, `nine-part-machine-box-office`) | **141–169** *(339–371)* | 80–283 KB | 0 | — | All cut ~55–60% vs `f5e9057905` (and another -10 to -13 rows each with `#11612`!) |
| **27-Page Total** | **4,168 → 3,844** *(9,713)* | **8.39 MB** | **1,985 → 1,785** *(7,854)* | **25 / 59** | **Combined 17,567 → 6,153 → 5,629 (-68.0%!)** |

### 2.2 Top Remaining Bottlenecks Found by W54 (Next Perf Wave Candidates)

| Priority | Bottleneck | Measured Cost on `main` | Fix Status |
|---|---|---|---|
| **1** | **Non-local clicks (34/59 presses wait for server)** | `habit-tracker`, `topics`, `two-sleeves`, `long-list`, `battleship`, `shadow-line` | **In complete run (`31605903c8`):** **`#11557` (Step 2)** + **`#11597` (Step 3 `time`)**; Step 4 (`#11604` whole-list) in W52! |
| **2** | **Reload wire bytes (8.39 MB across 27 pages) & `two-sleeves` 36.5 KB policy resend** | `two-sleeves` 1.2 MB reload & 39.8 KB/press (only 3.3 KB view diff); `line-4-is-bruno` 1.1 MB reload & 42 KB view diff | **In complete run (`31605903c8`):** **`#11373`** (-71% reload bytes!); policy-envelope trim queued next |
| **3** | **Repeated subscription snapshot reads across all 27 pages** | 46 snapshot-version rows on `counter` reload (90/136 rows across 5 subscriptions) | **PR Ready & Green (`#11612`):** cuts ALL 27 reloads **4,168 → 3,844 (-7.77%)**, first-open **10,138 → 9,465 (-6.64%)**, median reload **118 → 96 ms (-18.6%)**! |
| **4** | **Cold opens (>300 ms on 15/27 pages) & `long-list` first mark (2,036 rows)** | First solo mark promotes relation (2,036 rows); 10 `collection-length` queries burn **60,110/70,203 VM steps**; `text_sites` check burns **571/871 VM steps** per press | **Next perf wave** (after `#11612` lands) |
| **5** | **Displayed cards with numbers (SIDE-426)** | 1 projection + 2 reader + 1 writer row per card on hit/note/like (+4 reader / +3 writer on add); title-only already 0 slope | **Next perf wave** |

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
| Local clicks for short lists & text fields (`show-changes-at-once`) | **`#11512` & `#11540` Merged; `#11557` passed 8/8 complete run `52149091860` (2-file sync next!)** | **`#11512`**, **`#11540`**, **`#11557`** (`d3fe7d554e`) | **Counter `+ Increment` (25 ms) & `- Decrement` (32 ms) now `local: true` on `main`!** Step 2 (`#11557`) flips ticks, choices, add/remove rows across `habit-tracker`, `topics`, `two-sleeves`, `long-list`, `battleship` to `local: true`! |
| Don't load every card on card-list press + per-user page compute + list sharing | **Merged (`4e710bed33`, `3837154aeb`, `9f0e5467bc`, `f9861dfdc2`)** | **`#11490`**, **`#11509`**, **`#11351`**, **`#11294`** | **`#11509` cuts 100-page latency 68% (294 -> 94 ms) & RSS 56% (336 -> 149 MiB)**; **`#11351` skips unrelated pages**; **`#11294` cuts 100-card `hit` 2,456 -> 31 `rows_read` (-98.7%)** |
| Compose each linked instance once per read (SIDE-553) | **Merged (`1dc1d7c208`)** | **`#11348`** | Eliminates multi-second exponential recomposition on deeply linked pages |
| Skip old text edits on page load / press (`keep-view-results`) | **Merged (`408b976685`)** | **`#11545`** | At 1,000 earlier edits: page open **1,027 → 27 rows (-97.4%)**, press **2,063 → 63 rows (-96.9%)**; open & fresh pages agree on moved marks! |
| Browser WASM size headroom & trim | **`#11548` & `#11549` Merged (`841eaa4545`)** | **`#11548`** (1 MiB ceiling), **`#11549`** (-15.1 KB!) | **`#11549` trimmed 15,114 gzip bytes (`653,892 → 638,778` B)** — faster cold browser loads + zero behavior change; further shrink toward 250 KB target tracked later |
| Faster index rebuilds, append position, single change entry, saves during imports | **Merged (`7504b8b0ef`, `bb8dfc5398`, `3f09a1ead5`, `7ffd7cc2af`, `1b90ccc515`)** | **`#10976`**, **`#11448`**, **`#11266`**, **`#11555`**, **`#11556`** | 10× faster text-index rebuild, 3× faster list appends after edits (637 → 13 pages, -98%), 6-index add 19.9 → 11.6 ms (60k → 10k change records), unblocked saves during imports |
| New structural perf fixes from `bench-pages` (multi-visitor fan-out, projection row savings, label cache, 322-row load floor, 51-row PerSession floor) | **`#11541`, `#11408`, `#11561` Merged; `#11543` queued for 2-file sync (W36)** | **`#11541`**, **`#11408`**, **`#11561`**, **`#11543`** (`36837c0c0e`) | **`#11541` cut `lunch-poll` 10-visitor fan-out 73%**; **`#11561` cut `long-list` shared/personal 10-visitor edits -29%/-54%**; **`#11543` + `#11408` cuts 27-page total rows -58.9% (15,518→6,381, and even lower with `#11561`!)** |
| Cache immutable plans in browser | **Waiting on Q7** | `#11373` | Cuts repeat page-load wire bytes by ~71% |

---

### Track 2 — Security & Runtime Layers (`#11111`)
*What this track makes possible: One coherent security model where only labels and declared trusted UI protect people — eliminating ad-hoc refusals that break legitimate patterns while closing real confidentiality and authority leaks in the kernel.*

| Item | Status | PR / Branch | What This Makes Possible |
|---|---|---|---|
| Runtime layers guide & 16 plans; own-server media; copies keep readers; instance addresses; web pictures; nullable-key lookup leak (SIDE-551) | **Merged** | `#11111`, `#11407`, `#11527`, `#11175`, `#11126`, `#11381`, **`#11483`** | Clear architectural contract across all 5 layers; safe media loading; users keep private copies saved to Home after leaving a space; private keys can no longer leak via nullable-column lookups |
| Branch page sees only declared fields of its version | **Merged (`99936dd98e`)** | **`#11535`** (`codex/branch-page-declared-fields`) | Closed branch-page field leak on `main` (complete run `51931727427` passed) |
| Verifier rejects answer handlers that can act (SIDE-538) | **Merged (`96ae0f0c00`)** | **`#11511`** (WASM -357 B) | Ensures answer receivers cannot execute unintended side effects |
| Stricter labels on save & followed-release delete + FOLLOW-24 `COMPARISON=3` | **Merged (`d1b108510a`, `614483d3a4`)** | **`#11226`**, **`#11560`** | Authors can tighten a field's privacy and retroactively protect stored rows and branches |
| Removed member can no longer press (SIDE-443, High) | **`#11283` & `#11326` Merged; `#11547` in complete run `9bee6531ec`** | **`#11283`**, **`#11326`**, **`#11547`** (`95595748ea`) | Revoking someone from a space immediately cuts off their reads and presses |
| Release removes clause only when all alternatives released (specs#178/179) | **Held for specs commit + Berni notice** | **`#11460`** (`8c871328ea`, WASM 639,882 B) | Brings kernel in sync with merged `specs#178`/`#179` (`1ff59ebb`) and drops `SPEC-PENDING` |
| Withheld field withholds only itself (change 1.5 + SIDE-437 + 1.6) | **Waiting on `top/5046` & `#11531`** | `#11165`, `claude/first-text`, `#11336` | One private field never blanks an entire page, card, or copy button; defaults show cleanly until written |
| Layer plans Steps 0–7 (~103 remaining changes across plans 1–15, updated by `#11539`) | **`14.5` (`#11551`), `15.8` (`#11558`), `15.7` (`#11571`) Merged! `11.2` (`#11572`), `9.10`, `15.1`+`11.1` in W35** | Read `claude/plans-second-look` until `#11539` merges: `3.8` moved to step 6 (prereq for `9.5`); 12 new changes (`1.9`–`1.11`, `2.6`, `3.11`, `4.7` after `13.1`, `5.12`, `7.7`, `8.12`, `13.11`, `14.5` & `15.8` merged!); 11 expanded changes; Dec 26 "Drop the check" ruling removes invitation source-label refusals (`11.8`/`11.10`, needs specs PR D before `11.8`) | Removes all remaining wrong-layer refusals and brings the entire runtime in line with `#11111` without breaking invitations or cross-space file/value passing |
| Cross-server row, position hiding | **Waiting on Q6, Q12** | `#11362`, `#11164` | Closes remaining federation-handle and mutation-count leaks |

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
| Resolved `#11200` conflicts batch + error messages + load-check repairs | **`#11474`, `#11477`, `#11047`, `#11456`, `#11243`/`#11470`/`#11480` Merged; `#11481` sync in W36; `#11249`–`#11372` in W34** | **`#11474`**, **`#11477`**, **`#11047`**, **`#11456`**, **`#11243`**, `#11481`, `#11249`–`#11372` | Cleared core language/diagnostics/load-check backlog; `CF_CHECK_LOADS=1` is now **100% green on `main` (569/569)**! |
| Rules & time (`once`, scheduled events, reactive cross-instance calls) | **Planned (Wave 3)** | `#11161`, `#11063`, `#11064`, `#11068`, `#11251`, `#11254`, `#11342` | Automated background rules run on schedule and on data changes without waiting for a user to open a page |
| Remaining language plan steps (`language-and-runtime-features.md` 1, 3, 4, 6–10, 16–18, 20, 22, 25) | **Planned** | Various | Completes the bottom-up pattern language foundation |

---

### Track 5 — Multi-Space, Embedding & Groups
*What this track makes possible: Patterns compose across spaces and embed parts cleanly, and teams manage access through reusable groups instead of manually duplicating member lists.*

| Item | Status | PR / Branch | What This Makes Possible |
|---|---|---|---|
| Broken-space resilience, closed-space recovery, cross-space event sessions, part addresses (12.2), single-session embedding plan (`#11536`) | **Merged** | `#11297`, `#11163`, `#11437`, `#11510`, `#11168`, `#11175`, **`#11536`** | One broken or slow space no longer freezes a page; pages know embedded part addresses; `12-embedding.md` updated for single-session proxying |
| Root shows linked instance value | **Waiting on Q5** | `#11140` (`b3c6d4d41a`, needs repeat complete run) | Home and space roots can surface live data from child instances |
| **Embedding 12.1–12.6 (owned here, Dec 26 ruling)** | **`12.3` Step 1 (`#11559`) passed 8/8 complete run `52149091860` (2-file sync in W36); `12.1` prereqs `#11192`+`#11248` in W33!** | `12-embedding.md` (`#11536` merged); order `12.1 -> 12.3 -> 12.4 -> 12.5 -> 12.6` (`#11559` `watchers` "readers unknown" passed complete run; `12.6` needs `9.6` + settling `CONN-26` event signatures) | Browser keeps `connect-src 'self'` and subscribes to every embedded part over its one session with no cross-space/server branch; page's server proxies remote-server messages in both directions in `12.6` without evaluating or storing the view |
| Groups in labels & space membership (plan 16, ~4,400 lines) | **Planned (16.1–16.2 unblocked)** | `H/plan-groups.md`, `claude/group-readers-test` | Open a space or private field to a dynamic group; joining/leaving the group updates access automatically |

---

### Track 6 — Agents, Trusted UI & Intention Engine
*What this track makes possible: People can trigger capable agents directly from buttons or commands with clear authority boundaries, automatic revocation when access ends, and registry skills.*

| Item | Status | PR / Branch | What This Makes Possible |
|---|---|---|---|
| Registry skills in Rust harness | **Merged** | `#10967` | Harness models can discover, acquire, and use skills from configured registries |
| Press triggers agent act (8.5) + stable `members()` + limits survive answers & cross-space calls | **Next (Wave 2)** | `#11150`, `#11432`, `#11482`, `#11517` | Buttons can invoke agents directly; agent work stops cleanly when access is revoked and preserves session limits across spaces |
| Harness skills small follow-ups (256 files / 16 MiB, `disable-model-invocation`, `not-found` error) | **Planned** | `PLAN.md` §6 Faults | Popular community skills install reliably with accurate error codes |
| Intention engine (`docs/plans/intention-engine.md` items 2, 4, 7) | **Planned** | Depends on 6.7 & rules/time | Declarative wants/intentions connect user goals to automated pattern/agent execution |
| Paid-request daily caps | **Waiting on Q8** | `#11513` | Prevents runaway unattended LLM/agent spend |

---

### Track 7 — Showcase Gaps, FabriChat Shared Pieces & Quality Sweep
*What this track makes possible: Real multi-user apps (FabriChat, Topics, and the 14 showcase patterns) work end-to-end in the browser without missing gestures, hangs, or silent bugs.*

| Item | Status | PR / Branch | What This Makes Possible |
|---|---|---|---|
| **FabriChat "Shared pieces" & "Attach a piece"** (`PLAN.md` §6.1) | **Merged (`3aa33c9500`)** | **`#11542`** (9 Chrome tests, 602 pattern tests) | Users can attach, share, view, and remove live pieces from Home in an empty FabriChat room! |
| `CF_CHECK_LOADS=1` comparison fixes + hanging `gesture_delivery` test diagnosis | **Planned** | `PLAN.md` §6 Faults | Makes load-check verification trustworthy on `main` and ensures no server rate-limit hang hits users |
| Remaining ~25 showcase gaps (`plan-showcase.md` §2) | **Planned** | Various | Every real-world showcase pattern works cleanly end-to-end |
| Review findings sweep (54 high, 312 medium, 353 low) | **High alongside speed; Med/Low after** | `tmp/row-review/REPORT.md` | Systematically burns down remaining runtime edge cases after speed goals are hit |
