# Decisions for Berni

Branch: `codex/runtime-features-plan`
Last updated: 2026-12-26 03:45 (UTC-5)

This file tracks open trade-offs, design questions, and PRs that need Berni's call before merging or closing. Pure wins without big trade-offs are merged directly once verified, self-reviewed, green in CI, and cleared through the required complete run.

## Operational status (2026-12-26 03:45 UTC-5)

- **`#11475` (`3da5b2b063`) is live** on `toolshed` (`54042479fa`, deployed 2026-12-26T08:27:18Z).
- **`#11382` (`daa781e951`) is also live** on `toolshed` (`54042479fa`), so the December 26 compiler plan-form PRs are unblocked.
- **Updated guidance from Berni (2026-12-25, 21:39–21:40):**
  - Security issues and branches may be pushed publicly (not launched yet); keys, credentials, tokens, and personal data stay private.
  - Up to 5 concurrent Codex workers running `gpt-6.3-astra` with `model_reasoning_effort=xhigh`.
  - Strictly follow `#11111` (`docs/development/runtime-layers.md`) in every change and review.
  - Target instant in-pattern clicks (a few frames at most) with minimal server work, tracking rows loaded (`deno task bench-pages` / `pages.work.json`) as the primary signal alongside timing.

---

## 1. PRs ready/tested but waiting on Berni's trade-off decision

| PR | Issue / Trade-off | Recommendation / Options |
|---|---|---|
| ~~**#11483** (Q20)~~ | **Decided (Yes, 2026-12-26 05:15) & Merged as `7189613415`** — SIDE-551 closed. | Done |
| **#11291** | Green with `main` merged in. Removes `x` and `y` (window coordinates) from `onPointerMove` purely for privacy, because a pattern could infer roughly how long a private name on a button is. | Decide whether removing `x`/`y` from `onPointerMove` is worth the functionality loss. |
| **#10952** | `main` merged in; looks good in Chrome. One test (`row-assets.test.ts` ~L3110) fails because the refusal banner can lie over a value that the next press confirms, blocking presses until "Dismiss". | Choose: **(1)** tell the person to dismiss first, **(2)** hide the message when a press begins and count it, or **(3)** reserve layout space (shifts the page). |
| **#11362** | Agreed in review. A row that a page passes to a card on another server and gets back is no longer treated as the page's own row; gain is safety only. *(We will verify whether this works on `main` today — if not, nothing is lost and we can merge after a complete run.)* | Decide if main currently allows this pattern; otherwise merge as pure safety win. |
| **#11383** | Wished lists of records — green and comments answered. Causes patterns with a wished list of records (e.g. FabriChat's manager) to get a new plan that does not match their stored lock: installed pages keep working and automatic followers update, but until the owner runs `--update-lock`, older-save branches cannot merge, the shell cannot create a room from an unpublished pattern, and `#11237` could not replace the plan. | Choose: **(a)** merge `#11383` and update locks, or **(b)** first teach the compiler to accept the stored lock of such plans (scope unknown). |
| **#11140** | Currently in complete run `51921168008` (managed by its own session). Two questions: **(1)** slow updates (up to 2.3 s at 16,384 reads, though `#11348` follows directly to fix exponential recomposition), and **(2)** every press on a root showing another instance's value (or having a slot for one) now waits for the server. | Answer both before merge (see `1140-review.md`). |

---

## 2. Open questions from `PLAN.md` §8.2

| # | Question | Recommendation | Blocks |
|---|---|---|---|
| 4 | Merge `specs#169` (a direct command can stay with a stored text)? | Yes | `#11150` lands with a `SPEC-PENDING` marker until then |
| 6 | What does "me or the team" mean in a list's readers? ("me" alone is decided: the current user) | — | Second release of group labels |
| 16 | `#11373`: private plan text stays in browser storage; a false server learns hashes of kept plans; an older build leaves plans longer. Acceptable? | Read `#11373` browser part first | `#11373` |
| 18 | Daily limits of 5,000 paid requests/space for people and 1,000 for chains nobody started — right? | — | `#11513` |
| 21 (`#11539`) | Deleting a row with a `TrustedActionWrite` field: require the declared press (assumed in `13.2`), or treat deletion as an ordinary write? | Require press (`13.2` assumed) | Plan 13 (`13.2`) |
| 22 (`#11539`) | `runtime/agent-browsing/` custom label/consent rules (2026-12-21): keep until `8.7` and `8.8` land (assumed), or drop with `8.7`? | Keep until `8.7`+`8.8` (assumed) | Plan 8 (`8.7`, `8.8`) |

*(Note: Question 14 — pushing `claude/rule-of-the-last-version` and `claude/keep-deleted-fields` — was cleared by Berni on 2026-12-25 21:39 once `#11226` merges and checks pass.)*

---

## 3. Open questions from `plan-upgrades.md` §3

*(Questions 1, 2, 12, 16, and 17 were already answered on December 25.)*

| # | Question | Recommendation | Blocks |
|---|---|---|---|
| 3 | Unused spaces start converting to a new format one day after the server learns of it? | Yes | Background conversion |
| 4 | Only whoever runs the server sees how many are left, for now? | Yes | Background conversion |
| 5 | Build the conversion only when we first want to drop an old format? | Yes | Background conversion |
| 6 | Servers try an update on hidden data during the rollout, before switching over? | Yes | Blind runs |
| 7 | Watershed's report goes to the labs maintainers, as a file on the server that only they can read? | Yes | Blind runs |
| 8 | Add one line about the plan comparison in the list of CI checks in `AGENTS.md`? | Yes | That line only |
| 9 | Write a short design for Watershed going back by itself? | Yes | That design |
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

*None yet.*

---

## 7. Operational reminders

- Paused Claude tabs still have "Auto-fix" on for at least `#11144` and `#11407` — always fetch before pushing and leave active sessions' PRs to them.
