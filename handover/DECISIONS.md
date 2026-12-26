# Decisions for Berni

Branch: `codex/runtime-features-plan`
Last updated: 2026-12-25 21:41 (UTC-5)

This file tracks open trade-offs, design questions, and PRs that need Berni's call before merging or closing. Pure wins without big trade-offs are merged directly once verified, self-reviewed, green in CI, and cleared through the required complete run.

## Updated guidance from Berni (2026-12-25, 21:39–21:40)

- **Security issues and branches may be pushed:** We are not launched yet, so describing security issues and pushing branches (including this plan, this decisions file, and security fix branches like `claude/rule-of-the-last-version` and `claude/keep-deleted-fields` once ready) is allowed. Actual keys, credentials, tokens, and personal data stay private.
- **Execution setup:** Up to 5 concurrent Codex workers running `gpt-6.3-astra` with `model_reasoning_effort=xhigh` (still capping local Rust builds to 1 at a time with 4 jobs and staying above 25 GB free disk).
- **Runtime layers (`#11111`):** Strictly follow `docs/development/runtime-layers.md` in every change and review.
- **Performance target:** In-pattern clicks should feel instant (a few frames at most) with minimal server work (incremental updates and indexed SQLite queries rather than rereading/recomputing). Track rows loaded (`deno task bench-pages` / `pages.work.json`) as the primary signal alongside timing.

---

## 1. Open questions from `PLAN.md` §8.2

| # | Question | Recommendation | Blocks |
|---|---|---|---|
| 4 | Merge `specs#169` (a direct command can stay with a stored text)? | Yes | `#11150` lands with a `SPEC-PENDING` marker until then |
| 6 | What does "me or the team" mean in a list's readers? ("me" alone is decided: the current user) | — | Second release of group labels |
| 16 | `#11373`: private plan text stays in browser storage; a false server learns hashes of kept plans; an older build leaves plans longer. Acceptable? | Read `#11373` browser part first before deciding | `#11373` |
| 18 | Daily limits of 5,000 paid requests/space for people and 1,000 for chains nobody started — right? | — | `#11513` |

*(Note: Question 14 from `PLAN.md` §8.2 — whether `claude/rule-of-the-last-version` and `claude/keep-deleted-fields` may be pushed — is cleared by Berni's 2026-12-25 21:39 guidance, once `#11226` is merged and their tests/checks pass.)*

---

## 2. Open questions from `plan-upgrades.md` §3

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

## 3. Open questions from `plan-showcase.md` §3

| Question | Recommendation | Blocks |
|---|---|---|
| May items 2 and 3 be checked by this agent rather than their old Claude sessions? | Yes — verify on `main` and close or port as needed | Showcase items 2 and 3 |
| Who confirms in Chrome what a new builder made? | A second agent session using the *Confirm* lists, or Berni (never the builder itself) | Showcase items 29, 31, 47, 50, SIDE-437 |
| Item 15: who can mute a sound that a pattern plays, and where? | The listener, at the control itself, remembered for that person | Showcase item 15 |

---

## 4. Older open PRs (`< #10898`)

*To be populated with one-line summaries and keep/close proposals after refreshing `data/prs.py` following the 6-hour pause. None will be closed without Berni's yes.*

---

## 5. New trade-offs encountered during execution

*None yet — execution begins after the 6-hour pause.*

---

## 6. Operational notes for Berni

- Will report when a server carrying `#11475` (`3da5b2b063`) is live on Watershed.
- Reminder from `PLAN.md` §8.2: some paused Claude tabs still have "Auto-fix" on for at least `#11126`, `#11144`, `#11175`, and `#11407` — we will always fetch before pushing and leave active PRs to their own sessions.
