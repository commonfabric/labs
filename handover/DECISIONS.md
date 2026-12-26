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
| **#11483** (Q20) | Press is refused if its handler looks up a private value in a nullable column and stores the answer where everybody can read it. Today it is stored and the private value leaks. Non-nullable columns are refused already. Already passed joint complete runs. | **Yes** — merge (closes SIDE-551 high leak; matches non-nullable column behavior). |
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

## 5. Older open PRs (`< #10898`)

*Populating from live `prs.tsv` once the refresh completes. None will be closed without Berni's yes.*

---

## 6. New trade-offs encountered during execution

*None yet.*

---

## 7. Operational reminders

- Paused Claude tabs still have "Auto-fix" on for at least `#11144` and `#11407` — always fetch before pushing and leave active sessions' PRs to them.
