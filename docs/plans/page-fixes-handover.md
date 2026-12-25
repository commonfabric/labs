# Handover: repairs of pages that fail without a reason

State of 25 December 2026, 16:05 (UTC-5). This file is for whoever
continues these repairs. It lives only on the branch
`claude/page-fixes-handover` and is not meant for `main`. Check every state
below against GitHub before you act on it.

The review session keeps the list of findings (the `SIDE-…` numbers) and does
the merges. Its handover is `docs/plans/row-runtime-review-handover.md` on
`claude/final-sweep`. This session does not merge.

## Where things stand

- Work stopped because of a usage limit. Helpers, builds and the test server of
  this session are stopped. No complete run of all tests was ordered for the
  three new heads below.
- `main` was at 7894844834. #11176 and #11200 were not on it.
- Three heads were pushed after 16:00 and had not been compiled anywhere
  when this was written: #11443, #11321 and #11316. Read their CI first.

## Open pull requests

| Pull request | Head | State | What is left |
| --- | --- | --- | --- |
| #11443, defaults of a part (SIDE-419) | 1be403274e | draft, new head | CI; Clippy and a complete run; replace the paragraph "Results at e58b6acbdc" in the description; take it out of draft. It goes before #11165. |
| #11321, say when a value is not kept (SIDE-267) | 673b053748 | ready for review, new head | CI; share the complete run with #11443; put the link and the counts in the description. |
| #11316, created instances follow a save (SIDE-68) | 6f973a3b94 | draft, new head | CI; see below. |
| #11296, a failing part loses only its place (12.7a) | bb8ebe178c | CI was green; conflicts with `main` | A complete run and the open-tab check at this head were ordered from the coordinating session. Ask whether they ran. Then take `main` in and update the description. |
| #11317, a page recovers after a limit (SIDE-167 part 2) | c7b9307dbf | draft; CI was green; conflicts with `main` | A complete run was ordered as for #11296. Clippy has not run on this head. The review session agreed to merge after both. If the head changes after that run, say what changed. |
| #11371, an open page subscribes again (SIDE-357) | 7fda058759 | draft; conflicts with `main` | Waits for #11131 (another person's draft; do not write there) and #11317. |
| #11405, keep typed text (SIDE-404) | 5395ffdecd | draft; conflicts with `main` | Waits for #11321. Checked in a browser. Its CI fails at the coverage gate, because it contains an older #11321; taking `main` in after #11321 merged should repair that. The repository gates have not run. |
| #11295, shared list indexes (SIDE-174) | c09285bb4a | draft; conflicts with `main` | A check with 2,000 and 200,000 lines, by the coordinating session. Take `main` in only when the review session says so. |
| #11362, rows that another server names (SIDE-287) | e5f9cfb75b | ready for review, no conflict | The "servers" part of the complete run. Agreed by the review session after that. |
| #11309, fields of returned lines (SIDE-203 part 2) | 36b210c9b8 | draft; conflicts with `main` | Waits for #11362 and #11249. The review session has read it up to 68015a28dc. |
| #11386, root page without required evidence (SIDE-383) | be1534494c | draft, CI green | Close it when #11165 is on `main`; the repair moved there. |

What changed in the last merges of `main`:

- #11443: no conflict, and its own change is the same as at e58b6acbdc.
- #11321: four files with conflicts, both sides kept in each.
- #11316: the helper that wrote it was stopped after the merge and before the
  commit. There was no conflict, but nobody read what `main` changed near its
  code. That reading is still to do.

### #11316

- It contains #11295, so it cannot merge before that one.
- With it, a save that is accepted today is refused if a created pattern changes
  in a way that LIFE-12 forbids. The owner has not decided about this, nor about
  the exception in LIFE-15 for removed patterns.
- The description needs the results of CI and of a complete run.
- When it is close to its merge, tell the sessions "updates-server-recompile"
  and "updates-save-baseline" (#11226).
- A second pull request is planned for spaces that follow releases.

### #11371, after #11131 and #11317

1. Take `main` in. `support/instance_bindings.rs` then has `root_instance`
   twice; #11296 brings the same function. Remove one.
2. Add the test `side-379-test-for-11296.patch` from the notes folder and run it.
3. Answer `busy` when a release fails at a limit, with one wire test.
4. Write one common sentence for CLIENT-25 with #11317.
5. Afterwards, as a pull request of its own: directory pages that recover from a
   limit, with at most one new evaluation per second.

## Branches without a pull request

- `claude/tab-field-of-a-part-on-the-main-page` (7ca8cf4856), SIDE-439: a part of
  a space's main page gets its tab fields. Never compiled. It is built on #11443.
  Take `main` in after #11443 merged, then open a draft.
- `claude/refused-page-stays` belongs to #11461, which was closed because it named
  the wrong cause. It can be deleted.

## Not started

- SIDE-481: a row passed to a part of another program. Start with a test, after
  SIDE-439.
- SIDE-444: a handler that creates a card with an absent optional value. Start
  with a test.
- SIDE-460: an absent value for a field that requires evidence. After #11443 and
  SIDE-386. Plan: `absent-value-with-evidence-plan.md`.
- SIDE-415: an open tab stays refused after the browser's own limit. After #11296
  and #11317. Plan: `SIDE-415-plan.md`.
- SIDE-353: two pull requests after #11362 and #11309. Plan:
  `SIDE-203-returned-lines/SIDE-353-plan.md`.
- SIDE-167 part 3: measure what the limit counts, and send the numbers to the
  review session before changing it.
- 12.7 parts c and d. Pages whose part has a button with a handler of its own
  still fail, also when the page passes every field. #11443 does not change that.

SIDE-447 (the mail page reconnects without end) was not reproduced on a local
server with 100,000 messages. It was seen once, in run 51821217987.

## Files that are not in Git

The plans and test files named above are on the owner's machine, in the notes
folder of the session "Pattern creation eval loop"
(`side-session-notes/local_de43de02-a1ff-4e92-b720-336667b9407c`). The folder
`fixes-204521b8` there has the files of the browser check for #11405, the mail
page, and the test-only changes of the local branch
`claude/sub-pattern-lists-verbs`.
