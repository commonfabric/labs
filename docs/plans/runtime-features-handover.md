# Runtime features: handover of the coordination (December 25, 2026, 16:00)

All agents stop because of a usage limit. This page says how to continue. The
review session's handover is `docs/plans/row-runtime-review-handover.md` on
`claude/final-sweep`. Notes of each helper and session are on the owner's Mac in
`tmp/runtime-features/handover/` (one file each), rules for everybody in
`tmp/runtime-features/shared.md`, the running log in
`tmp/runtime-features/questions-for-berni.md`. The plans are on main:
`docs/plans/runtime-layers/`, `docs/plans/show-changes-at-once.md`.

## 1. Main and Watershed

- Main at 15:51: 7894844834 (#11488), before it 2f6f962025 (#11500), cb4bea1018
  (#11508), 319ebf4156 (#11330).
- #11508 repairs the message text that was missing after "Send". Main's red runs
  from 97bc3ffa96 to 3da5b2b063 failed only at that step ("uses the Home profile
  for FabriChat and Lunch Poll …"). Check main's run at cb4bea1018.
- Watershed runs 193741378f. Main deploys itself. Nobody rolls Watershed back
  past #11134 until a server with #11475 (3da5b2b063) is live.

## 2. Do these first, in this order

1. **#11210** (fd78d000cc): ready. Browser files pass (run 51841481963), CI
   green, no open comment, the owner said yes. Look once whether #11508 changed
   one of the same functions (row-client-host.ts, pending.ts, renderer.ts); if
   so, take main in and test again.
2. **#11200** (fab8142e23; contains #11176): missing only the browser run
   51840853131 (row-entry passes separately, 13 of 13, run 51845124049) and the
   join with main 2f6f962025 (run 51846328295). Then merge fab8142e23 and close
   #11176 as included. All other server changes wait for it; if it can't merge
   soon, end that pause. Then the owner types one line in the tab of #11140.
3. **Removed people can still press** (SIDE-443, high, proven on main in run
   51845156440): a handler takes a person off the list of a role, and their next
   press on the open page is still stored. Repair: #11283, #11326,
   `claude/role-list-edited` (b23ae50360). Running: 51846933652; at the time of
   writing its newest test had never been compiled. Missing: a separate review
   (it ended without a result), complete run. The merge with #11200 is prepared
   and not compiled: `claude/role-list-with-11200`.
4. **A private value reaches a public field** through a lookup in a nullable
   column (SIDE-551, high, shown on main in run 51844403524). Repair: #11483
   (c23fec18f2), read and agreed. Running: 51846889858 (its leak test, two exec
   tests, Clippy). Missing: complete run.
5. **#11490** (757ef02439): a fault closes a whole space for some seconds. Its
   complete run has begun (8 parts; see `handover/checks-on-github.md`).
6. **#11145 with #11156** (d2493eb118; homes that stop opening after a list is
   added): complete run after #11200. The session of these two needs the owner's
   yes in its own tab.
7. #11168 (b3d8c0a6b5, agreed), #11163 (12e881b749, agreed), #11481
   (50c10f1512), #11351 (58d9c96a0c, contains #11490), #11400 with #11402 and
   #11511 (75265775d0).

The complete runs for SIDE-443 and #11483 have not been started. Ten jobs still
run on GitHub, and nobody waits for their results;
`handover/checks-on-github.md` lists them.

Browser-only changes: #11486 (f9dfb43aaf, green, a draft; two sentences are
missing in its description), #11493 (64da989486) and #11496 (318463afa9), both
green drafts; #11485 (4e8785191a) and #11484 (39c1dc1292, its last small commit
was not reread) wait for CI; #11499 (def105446d, agreed). Then one after
another: SIDE-547 (e777627480, `claude/early-press-order`), the follow-up on the
sending sign (`claude/sign-when-a-waiting-text-goes`, 40931f1259), #11516
(ba620e26bc).

Not ready:

- #11514 (83b43181a6): tests without the repair for cf-textarea, and one test
  hangs.
- #11492 waits for #11192. #11192 has a fault of its own: another person's edit
  that arrives between a refusal and the saved text can close the page.
- `claude/keep-a-lost-answer` (4a83be22eb, SIDE-526) doesn't compile (E0521 in
  the exec crate); #11320 and part C probably have the same error.
- The caret change (label commit dd62e3fb1b): in both of its label tests a
  reader gets a value and a caret that they may not see. Whether the test or the
  server is wrong is open. Don't merge it before that is known.
- #11506 has never compiled to the end.

## 3. Order between pull requests

- #11393 before #11470 (dc4b0a93fd). A text merge alone is unsafe; #11470's
  label test must pass on top.
- #11480 before #11243 (SIDE-552: a rule never finds what the main page offers),
  unless a test shows that a rule doesn't store a private value of the main page
  as public with #11243 alone. Four review questions on #11243 are in
  `handover/ac83.md`.
- #11204 before the mail import branch; #11465, then the caret change, then
  #11509 (exec_core/world.rs).
- #11186, #11250, #11297 directly one after another, after #11200.
- #11165 joined with #11200 is draft #11515; its complete run waits for a green
  head.
- New plan forms not before December 26: #11343, #11165, #11449, #11236,
  SIDE-381, SIDE-223 step 2.
- #11330 and #11361 changed server functions: other branches can merge without a
  text conflict and then not compile.

## 4. FabriChat's speed

One typed character with 10,000 messages takes 255 ms on the server (run
51844732704): 86 ms check one field, because `refresh_controls`
(directory/application/event.rs) loads every list; 158 ms make the page again
(rows 74, views 70); 8 ms the rest.

1. `claude/typed-field-check` (about 10 lines, untested when this was written):
   expected 170 ms. It touches a permission check: tests for a field in a list's
   row, a control that the page no longer shows, and a field that the person may
   not write.
2. One press with 1,000 messages takes 52 ms, of it 22 ms without a name.
   Measure that before anybody keeps rows or results.
3. The design for kept rows and results is agreed:
   `tmp/runtime-features/directory-path-kept-state.md`; no limit is raised.

## 5. Questions for the owner

1. Should creating a card be refused if a field that needs proof is filled in
   without it? (I recommend yes.)
2. Should an agent's waiting work stop when its access is taken away or expires
   after 30 days? (I recommend yes; #11482 does it.)
3. FabriChat's "Shared pieces" and "Attach a piece" can't be filled by anybody.
   Hide them until people can add pieces (recommended)?
4. The ruling on specs#158, needed for change 3.4.
5. #11237 (b7d2ed1dd1): may somebody rehearse it on a copy of a space with real
   data, and which space?
6. What "me" and "me or the team" mean in a list's readers. Merges in the specs
   repository are only the owner's.

## 6. Rules that are easy to miss

- "Status" is required; nobody goes around it. Every comment gets an answer
  before a merge. Our own pull requests only.
- A complete run: Clippy (native and wasm), both Rust halves, the previous
  deployment both ways, "servers", "loads" (CF_CHECK_LOADS=1), "browser" (now
  two jobs), open tab where it matters. Zero executed tests count as red.
- Tests that are meant to fail without a repair must name a test that ran and
  failed; run 51845237582 is green wrongly (compile error).
- `CF_CHECK_LOADS=1` fails on main too: see the list in `shared.md`.
- The checks run on the branch `claude/checks-on-github`, which is never merged
  and is deleted when its list is empty.
- The 14 private showcase patterns never go to a public branch, test, log or
  GitHub run.
