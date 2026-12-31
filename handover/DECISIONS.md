# Decisions for Berni

Branch: `codex/runtime-features-plan`
Last updated: 2026-12-31 09:46 (UTC-5)

This file tracks open trade-offs, design questions, and PRs that need Berni's call before merging or closing. Pure wins without big trade-offs are merged directly once verified, self-reviewed, green in CI, and cleared through the required complete run.

## Operational status (2026-12-31 09:46 UTC-5)

- **209 PRs landed on `main` (`acd36aeeaa`) · All Q1–Q18 questions decided by Berni!**
- **Dec 31 decisions from Berni (Q9–Q18):**
  - **Q9 (`specs#169`):** Merged by Berni in `commonfabric/specs` -> refresh snapshot & drop `SPEC-PENDING` on `#11150`.
  - **Q10 (`"me or the team"`):** Option A — static at write time (`rowAuthor | Group<"team">`).
  - **Q11 (`specs#173` / `#168`):** Option A — yes to both (allow tainted agent text in declared-reader fields; close `specs#168` once `specs#173` merges).
  - **Q12 (`#11164`):** Not worried about keeping the leak open; build per-viewer cursors / compact reconnect diffs (**Option B**) *only if* they make a material difference on faster connections — otherwise merge `#11164` (**Option A**). Needs fast-connection measurement first.
  - **Q13 (`plan-upgrades.md` Q8/Q10/Q11/Q15; defer Q3–Q7/Q9):** Approved as recommended, **with guardrail**: come back to Berni if Q10 or Q15 require heavy extra tracking machinery.
  - **Q14–Q15 (Showcase + 52 obsolete PRs `<= #10531`):** Approved, **explicitly excluding `#11165` and `#11472`** (which Claude will finish or supersede). Closing the 52 obsolete PRs (`#3861`–`#10531`) now; keeping the 11 keep/review PRs (`#10570`–`#10846`).
  - **Q16 (`13.2` — Deleting a row with `TrustedActionWrite`):** Option A (require declared press to delete the row) **AND** update the spec so it is explicit that deletes are writes.
  - **Q17 (`runtime/agent-browsing/` custom rules):** Option B is fine *if* the end state (`8.8` standing instructions) comes soon (part of this plan) and does not limit functionality.
  - **Q18 (`#11649` DEFLATE vs Option C structural dedup):** Option A (`#11649`) is fine AND Option C is a major perf win too — `#11692` (Option C zero-BREACH structural dedup: `−27.5%` press / `−14.5%` reload bytes) is already merged on `main`, and we will also sync/verify `#11649` on top of `#11692` (and investigate further structural protocol dedup in future waves).
- **Standing pre-launch compatibility policy (Berni, 2026-12-27 21:20):** Backwards compatibility is **not** required pre-launch, **except for the `topics` pattern** — and even for `topics`, an explicit migration is fine if necessary.
- **Updated guidance from Berni (2026-12-25, 21:39–21:40):**
  - Security issues and branches may be pushed publicly (not launched yet); keys, credentials, tokens, and personal data stay private.
  - Up to 5 concurrent Codex workers running `gpt-6.3-astra` with `model_reasoning_effort=xhigh`.
  - Strictly follow `#11111` (`docs/development/runtime-layers.md`) in every change and review.
  - Target instant in-pattern clicks (a few frames at most) with minimal server work, tracking rows loaded (`deno task bench-pages` / `pages.work.json`) as the primary signal alongside timing.

---

## 1. PRs ready/tested or recently decided

| PR | Issue / Trade-off | Recommendation / Options |
|---|---|---|
| ~~**#11483** (Q1)~~ | **Decided (Yes, 2026-12-26) & Merged as `7189613415`** — SIDE-551 closed. | Done |
| ~~**#11291** (Q2)~~ | **Decided (Option A, 2026-12-27)** — Merge as written (remove `x`/`y` from `onPointerMove`, keep `fractionX`/`fractionY`); unblocks `#11300`. | Queued for sync & merge |
| ~~**#10952** (Q3)~~ | **Decided (Option 2, 2026-12-27)** — Auto-dismiss refusal banner when a new press begins and count the press. | Queued for fix & merge |
| ~~**#11383** (Q4)~~ | **Decided (Option A, 2026-12-27)** — Merge now; no old-lock backwards compatibility required pre-launch (except `topics`, where migration is fine). | Queued for sync & merge |
| ~~**#11362** (Q6)~~ | **Decided (Option A, 2026-12-27)** — Merge as pure safety win (`topics` unaffected). | Queued for sync & merge |
| ~~**#11140** (Q5)~~ | **Decided (Option A, 2026-12-27)** — Merge `#11140` (`#11348` compose-once already landed; 1 unused UI corner case accepted for follow-up). | Queued for sync & merge |

---

## 2. Open questions from `PLAN.md` §8.2

| # | Question | Recommendation | Blocks |
|---|---|---|---|
| ~~4~~ | ~~Merge `specs#169` (a direct command can stay with a stored text)?~~ | **MERGED by Berni (Dec 31)** | Refresh snapshot & drop `SPEC-PENDING` on `#11150` |
| ~~6~~ | ~~What does "me or the team" mean in a list's readers?~~ | **Decided (Option A, Dec 31)** — static at write time (`rowAuthor \| Group<"team">`) | Second release of group labels |
| ~~16~~ | ~~`#11373`: browser plan caching (71% smaller reloads)~~ | **Decided (Option A, Dec 27) & Merged (`0fc8d5d9d6`)** | Done |
| ~~18~~ | ~~Daily limits of 5,000 paid requests/space for people and 1,000 for unattended~~ | **Decided (Option A, Dec 27) & Merged (`b4555488e2`)** | Done |
| ~~21 (`#11539`)~~ | ~~Deleting a row with a `TrustedActionWrite` field~~ | **Decided (Option A + spec update, Dec 31)** — require declared press & state explicitly in spec that deletes are writes | Unblocks `13.2` |
| ~~22 (`#11539`)~~ | ~~`runtime/agent-browsing/` custom label/consent rules (2026-12-21)~~ | **Decided (Option B if end state comes soon & doesn't limit functionality, Dec 31)** | Plan 8 (`8.7` / `8.8`) |

*(Note: Question 14 — pushing `claude/rule-of-the-last-version` and `claude/keep-deleted-fields` — was cleared by Berni on 2026-12-25 21:39 once `#11226` merges and checks pass.)*

---

## 3. Open questions from `plan-upgrades.md` §3

*(Questions 1, 2, 12, 16, and 17 were answered on Dec 25. Under Berni's Dec 27 pre-launch no-back-compat policy — keeping only `topics`, where migration is fine — Q3–Q7 and Q9 are deferred until launch.)*

| # | Question | Recommendation | Blocks |
|---|---|---|---|
| ~~3–5~~ | ~~Background conversion of unused spaces / old formats~~ | **Deferred until launch** (Dec 27 policy) | Post-launch format retirement |
| ~~6–7~~ | ~~Blind dry-runs on hidden user data during rollout~~ | **Deferred until launch** (Dec 27 policy) | Post-launch rollout safety |
| 8 | Add one line about the plan comparison in the list of CI checks in `AGENTS.md`? | Yes | That line only |
| ~~9~~ | ~~Write a short design for Watershed auto-rollback~~ | **Deferred until launch** (Dec 27 policy) | Post-launch rollback |
| 10 | A field or embedded pattern removed and brought back unchanged gets its old values back within about a day, unless someone new could see them; otherwise it starts empty and the save says so? | Yes | Last step of deleted fields |
| 11 | Give `claude/child-session-state-66b773` (repair for session values in embedded patterns, findings 8 and 10) its PR once tested and reviewed? | Yes | That PR |
| 13 | Drop proposal 1C and close `specs#168` once `specs#173` is merged? | Yes | `specs#168`, `specs#173` |
| 14 | An agent's text marked as possibly containing instructions may be stored in a field with declared readers, and keeps the mark (D2, worked example 13.11.3)? | Yes | `specs#173` |
| 15 | An update that breaks a connected pattern can be saved; the author sees which are affected, and their calls fail visibly? | Yes | Upgrades §2 item 7 |
| 18 | Merge `#11164` with slower reconnects once its tests pass and slow lines aren't cut off, and mention William Kelly and `mpsalisbury` because `common-cluster` is affected? | Yes | `#11164` |

---

## 4. Open questions from `plan-showcase.md` §3

| Question | Recommendation | Blocks |
|---|---|---|
| May items 2 and 3 be checked by this agent rather than their old Claude sessions? | Yes — verify on `main` and close or port as needed | Showcase items 2 and 3 |
| Who confirms in Chrome what a new builder made? | A second agent session using the *Confirm* lists, or Berni (never the builder itself) | Showcase items 29, 31, 47, 50, SIDE-437 |
| Item 15: who can mute a sound that a pattern plays, and where? | The listener, at the control itself, remembered for that person | Showcase item 15 |

---

## 5. Older open PRs (`< #10898`) — 63 PRs for Berni to decide

None will be closed without Berni's explicit yes. Grouped into **Keep / review** vs **Propose close (superseded / pre-compiled-row runtime prototypes)**.

### Keep or review before closing (11 PRs)

| PR | State | Title | Proposal |
|---|---|---|---|
| **#10846** | O | CFC: remove a clause only when every alternative is released | **Keep open** (proof work; `#11460` lands the runtime rule). |
| **#10814** | O | CFC: make the remaining five kernel decisions extractable by Aeneas | **Keep open** (CFC kernel Aeneas extraction/proof work). |
| **#10777** | D | CFC: track Rust chapter declarations and refresh eleven decision citations | **Keep / check** (CFC kernel spec tracking). |
| **#10767** | D | CFC stage 2 — Extract the integrity join and track Rust chapter functions | **Keep / check** (CFC kernel extraction). |
| **#10764** | D | Document how native kernel samples are checked against Lean | **Keep / check** (CFC kernel Lean verification docs). |
| **#10808** | O | Record tracker acceptance and archive the composition plan | **Check & merge or close** (docs archiving composition plan). |
| **#10804** | O | Skip unused declarations when lowering independent exports and list sorts | **Check** (compiled-row compiler/exec optimization; may still be relevant or superseded). |
| **#10794** | O | Plan live collection and query composition through instance references | **Check** (compiled-row plan doc; check if superseded by main). |
| **#10793** | O | Reuse unchanged row updates when a native client reconnects | **Check** (compiled-row server reconnect optimization; conflicts with main). |
| **#10646** | O | Prototype reactive native presentations with a shared Rust client | **Check** (native client prototype; conflicts with main). |
| **#10570** | O | docs(specs): Specify the agent harness in Rust, with its plan, targets | **Check** (check if superseded by `docs/specs/agent-harness/` on main). |

### Propose close — superseded prototypes / legacy runner / M0 benchmarks (52 PRs)

| PR | State | Title | Proposed reason to close |
|---|---|---|---|
| #3861 | O | feat(memory): scope core engine tables per space (migration, not flag) | Legacy TS memory engine (pre-compiled-row). |
| #4514 | O | feat(runner): Reactive Interpreter v2 — compile-the-ROG rewrite | Legacy TS runner (pre-compiled-row). |
| #4677 | O | feat(runtime): add explicit unavailable data flow | Legacy TS runtime (pre-compiled-row). |
| #4687 | O | feat(pattern-construction): add first-class serializable factories | Legacy TS pattern construction. |
| #5463 | O | docs(common): document what bounds a derivation's read | Legacy derivation docs. |
| #6084 | O | test(runner): cover the four lines whose coverage moved with the run | Legacy TS runner test. |
| #6239 | O | The startup banner names what is unusual, not everything resolved | Legacy server startup banner. |
| #7736 | O | docs(history): server execution ON against OFF on the topics benchmark | Legacy server-execution benchmark doc. |
| #8793 | O | docs(server-execution): a served run reads as the space's owner | Legacy server-execution doc. |
| #8995 | O | fix(runner): a schema declaration never carries TransformedBy | Legacy TS runner fix. |
| #9056 | O | perf(html): the reconciler resolves a rendered cell's target in place | Legacy HTML cell reconciler. |
| #9192 | D | perf(patterns): fold a FabriChat row's derivations into one per reader | Legacy FabriChat pattern perf. |
| #9633 | O | docs(perf): what served Topic reads and creates cost by board size | Legacy served-Topics perf doc. |
| #9726 | O | perf(runner): resolve a program without constructing a Runtime | Legacy TS runner perf (CI failing). |
| #9788 | O | docs(specs): compiled pattern language design | Early design doc superseded by `docs/specs/compiled-row-runtime/`. |
| #9907 | O | docs(plans): a plan for bounding what one slow action costs its server | Legacy server plan. |
| #9942 | O | prototype(pattern-compiler): front end, plan emitter, and minimal exec | Early prototype superseded by `runtime/core/compiler`. |
| #9992 | D | Compiled pattern language: executor on the runtime's storage | Early prototype superseded by `runtime/core/`. |
| #10008 | O | Leave a view client's space root to the server, send to Home without… | Legacy view-client prototype. |
| #10016 | O | Compiled pattern prototype: crate emits main's corpus, Topics | Early prototype superseded by `runtime/core/`. |
| #10036 | O | refactor(topics): fit source of Topics to compiled pattern subset | Superseded by compiled `patterns/apps/topics`. |
| #10047 | O | fix(perf-investigation): heap tools read a heap of > 2^24 nodes | Legacy Deno heap tool fix (check if still needed). |
| #10050 | O | fix(patterns): remove function-typed data, any, structural cell paths | Legacy patterns cleanup. |
| #10140 | O | feat(runner): compiled piece in runner behind compiledPatterns | Legacy bridge in TS runner. |
| #10148 | D | docs(currency-index): record the state of the work for a handover | Point-in-time handover note. |
| #10183 | O | feat(runner): scopes, write integrity, list documents and runtime | Legacy TS runner changes. |
| #10262 | O | fix(runner): change to space document reaches only per-user instance | Legacy TS runner fix. |
| #10316 | O | docs(plans): starting only the piece beneath a root that refuses it | Legacy TS runner plan. |
| #10337 | O | docs(plans): leave a started piece's space-key computations unrun | Legacy TS runner plan. |
| #10349 | O | docs(runner): measure nine cold render walk optimizations | Legacy TS runner perf doc. |
| #10397 | O | feat(agent-runner): carry a caller's label on a local job's request | Legacy TS agent-runner (conflicts; replaced by Rust harness). |
| #10434 | D | perf(memory): label-table compression groups repeats | Legacy TS memory perf (CI failing). |
| #10435 | D | perf(runner): keep consumed-label tries in a bounded table | Legacy TS runner perf. |
| #10452 | D | fix(runner): release a committed transaction from cells and frames | Legacy TS runner fix. |
| #10453 | D | perf(runner): build space root and supplied surface from module | Legacy TS runner perf. |
| #10454 | D | cf-harness: call_verb carries the run's label to handler's writes | Early cf-harness draft (CI failing; check if superseded on main). |
| #10457 | O | fix(runner): hold every write of a position a schema claims | Legacy TS runner fix (CI failing). |
| #10472 | O | feat(compiled-runtime): unified compiled relational runtime, WASM Plan | Early umbrella PR superseded by main. |
| #10481 | O | docs(specs): compiled row runtime as module specifications | Superseded by `docs/specs/compiled-row-runtime/` on main (conflicts). |
| #10487 | O | chore(core): establish the native and WebAssembly M0 gates | M0 milestone gate prototype. |
| #10489 | O | feat(memory): add a reference storage qualification probe | M0 milestone storage probe. |
| #10491 | O | feat(integration): exercise ACL scenarios through delayed cold file | M0 milestone ACL probe. |
| #10492 | O | feat(bench): exercise graph walks and CFC preparation at fixed history | M0 milestone bench probe. |
| #10493 | O | Measure Lunch Poll casts and recasts in three browsers (M0.2) | M0.2 browser benchmark prototype. |
| #10495 | O | feat(pattern-language): add compiled-row authoring declarations | Superseded by `base/pattern-language` on main. |
| #10497 | O | chore(pattern-language): survey four workload contracts | M0 workload survey. |
| #10499 | O | Start compiled row runtime implementation on fork of #10481 | Superseded by `runtime/core/` on main. |
| #10500 | O | feat(core): generate operation conformance vectors | M0 conformance vector generator prototype. |
| #10501 | O | feat(bench): observe first-time and existing Home in browsers | M0 Home browser bench prototype. |
| #10502 | O | feat(bench): exercise FabriChat first screen under M0 delay | M0 FabriChat browser bench prototype. |
| #10503 | O | feat(bench): exercise Topics in three browsers | M0 Topics browser bench prototype. |
| #10531 | O | docs(specs): an explainer for the compiled row runtime | Draft explainer (CI failing; check if superseded by main docs). |

---

## 6. New trade-offs encountered during execution

- **Q18 — `#11649` (`codex/perf-w73-press-wire-bytes`, `f3000ea614`):** Per-delivery WebSocket DEFLATE (`cf-row-v1.deflate`) for frames `>= 4 KiB` cuts 27-page press wire bytes **-52.3%** (`992 → 473 KB`) and reload wire bytes **-52.0%** (`5.48 → 2.63 MB`) — Battleship Ready `97.1 → 18.8 KB`, Bar 42 `293.6 → 60.3 KB`, Line 4 `66.5/55.6 → 16.7/15.4 KB`. However, compressing a single view delivery containing both viewer-readable secrets and attacker-controlled text over TLS creates a classic single-frame BREACH length-oracle side channel (and adds ~10–15 ms zlib overhead on loopback Ready).
  - **Options:** (A) Merge `#11649` as-is (accept TLS-observer BREACH, matching HTTPS/HTTP2 gzip); (B) Compress only label-homogeneous/public frames or structural headers; (C, recommended if zero BREACH surface desired) Hold `#11649` and shrink the 240 repeated placement/update frames structurally via wire ID interning/delta encoding without general DEFLATE.
  - **Decision (Berni, Dec 31):** Option A (`#11649`) is fine AND Option C is a major perf win too. `#11692` (Option C zero-BREACH structural dedup: `−27.5%` press / `−14.5%` reload wire bytes) is ALREADY merged on `main`; queued `#11649` for sync + measurement on top of `#11692` (plus deeper structural wire dedup where it cuts CPU & bytes further).

---

## 7. Operational reminders

- Paused Claude tabs still have "Auto-fix" on for at least `#11144` and `#11407` — always fetch before pushing and leave active sessions' PRs to them.
