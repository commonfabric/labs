# Plan for the next agent: finish the runtime work

Written December 25, 2026, about 21:00 (UTC-5), by the Claude session "Row-runtime transition
research plan" (the coordinator), with the sessions "Pattern upgrade policy" and "Topic 4885
showcase runtime plan". The owner is Berni (they/them), GitHub user `seefeldb`.

You need no access to those sessions. Everything you need is in this file, in the files it names
on this Mac, and on GitHub. **Keep this folder on this Mac**: some files name faults that are not
repaired or not public. H below is this folder. Set it in your shell:
`export H=/Users/berni/src/labs/tmp/runtime-features/handover`

## 1. What this is

`commonfabric/labs` holds a runtime that compiles small programs ("patterns") into "plans" and runs
them over rows that carry labels. A label says who may read a value. Rows live in "spaces"
(a person's Home, a team's space). The team uses it on a live server, "Watershed". Main deploys
itself there within about half an hour. Nothing on it counts as production.

About 200 pull requests of this work are open. Work stopped on December 25 at 16:00 because of a
usage limit, not because of a problem. Berni's request now: collect the work, wrap up what is
mostly done, and hand the rest to you.

**Berni's priorities, in their words**
- "day-to-day operation speed is vastly more important than import speed"
- On December 25: speed first. Presses and pages get faster before faults of medium or low
  severity are repaired. The goals are a page load under 0.3 s and presses that feel instant.
- "i want to first finish CFS transition and there is a bunch of work around wants/intention engine
  going on that needs to finish… so let's prioritize bottom up around language/runtime features"
- "generally automated work shouldn't have to wait for people to open the page"
- Trusted UI, also self-declared, "should e.g. allow agent calls. we're way too restrictive now to
  build a useful system."

## 2. Start here

1. Read `/Users/berni/src/labs/AGENTS.md`, `docs/development/runtime-layers.md` (the owner's ruling
   on what may refuse what), `docs/development/DEVELOPMENT.md`, and `skills/writing-code/SKILL.md`.
2. Refresh the state: `python3 $H/data/prs.py` (about 2 minutes) writes `data/prs.tsv`: number, author,
   draft (D) or open (O), mergeable, head, CI state, pending checks, open comment threads, area,
   title, failing checks. **Every state in this plan is from December 25, 20:50.** GitHub wins.
3. Look at main: `gh run list -R commonfabric/labs --branch main --workflow CI --limit 5`. At 20:50
   main was `6d08e76882`. The last finished run (3ab558bf24) failed in one browser step, "files a topic and
   synchronizes a reply in Topics UI". The runs of the four commits after it had no
   failure yet and were still going. The two runs before it failed in
   `t_server_18_stale_or_unretained_position_falls_back_to_full_window`, which #11520 repaired.
   If main is red, repair that first.
4. Do section 5 from top to bottom. While runs are going, take work from section 6.

**#11200 and #11210 are on main since 20:47.** The older notes say "after #11200" or "hold on server
changes" in many places. That hold is over.

## 3. Rules

**Merging**
- Berni: "for all the work here: please make PRs following repo guidance, with first a self review
  in a sub agent and addressing all its agent, then make the PR, address all comments while driving
  to green. merge unless there are tradeoffs i should chime in (most i expect to be pure wins)."
  For you, Berni said: "yes, the new agent can merge finished work if the builder agents don't already do it".
  Later that evening: "merging what can be merged (i.e. fully self-reviewed, all comments addressed, green and no new trade-offs i didn't rule on appeared.
  by trade-off i really mean that either option could work, if one is all upside and other is downsides, it isn't a trade-off and you can merge. security alone
  doesn't count as upside, except if there is no loss of functionality or generality)". So a change that only makes something safer and takes something away
  from people is a trade-off: ask.
  So before a merge, look whether the pull request's own session is active: new commits or comments in the last hours, or a note
  in this plan. If it is, leave the merge to it. Finished means everything below, and everything under "what is left" in section 5.
- A merge needs: green CI at the head, including the check `Status`; an answer to every review comment
  (`bash $H/bin/open-comments.sh 11483 …` lists open ones; the bot "Cubic" reviews a few minutes
  after each push, but not drafts); a description that is true for the final head; and a look at
  what main changed in the same files since the last merge of main.
- A change to `runtime/core/{server,store,exec,kernel,verify,compiler}` also needs the complete run (section 4).
  Browser TypeScript or documentation alone does not.
- Merge one head exactly: `gh api -X PUT repos/commonfabric/labs/pulls/N/merge -f merge_method=squash -f sha=FULL_HEAD`.
- After a merge, delete the build folder `runtime/core/target` of its worktree once nothing runs
  from it (`lsof +D` or `ps`). That is Berni's own rule. Leave the build folders of open work.
- Never: merge around `Status`, use `ACCEPT_COVERAGE_DEBT`, raise a coverage baseline to get green, or put the
  label `ci: full` on a flaky-test fix.
- Only Berni merges in `commonfabric/specs`. CFS `row-runtime` into main needs Berni's explicit yes.
- Don't push to colleagues' pull requests: #11191, #10821, #10634, #11131.

**Do not**
- Roll Watershed back past #11134 before a server with #11475 (3da5b2b063) is live. Don't deploy, or
  change a deployed server or a real space, by hand.
- Use the real key `/Users/berni/.cf/watershed.key`. `cf` takes it when `CF_KEY_FILE` is not set, and the
  shell sets it. Start every local `cf` with `env -u CF_KEY_FILE` and its own `--key` and `--server`. Never let
  a script answer a confirmation question of `cf`.
- Print the contents of `~/looms/primary`, or environments of processes (tokens).
- Run `launchctl bootout` or `signal-cli send`, change `xcode-select`, shared git settings or the Rust
  toolchain (pinned to 1.100.1).
- Delete something you did not create without looking at it. Ask if it holds anything unexpected. Stop only
  processes that you started, by their id.
- Use a bare `git stash` (all worktrees share it). Change a worktree with someone's uncommitted work.
- Search for or repair damaged data on Watershed.

**Private, never in a public branch, test, log, pull request or GitHub run** (`labs` is public)
- `/Users/berni/labs-worktrees/server-recompile-notes/HANDOFF.md`, `H/abf1.md`, the last part of `H/3202.md`,
  `H/plan-upgrades.md`.
- Two local branches that must not be pushed, by you or in another way, until Berni allows it:
  `claude/rule-of-the-last-version`, `claude/keep-deleted-fields`.
- The third, `claude/branch-page-declared-fields`, **may be pushed**: Berni said yes on December 25, once the fix compiles and its test
  fails without it. The yes covers this branch only. Its commit and pull request text must not carry anything from the files above
  about the two other branches.
- `InstalledPlan::endorse_operations` gets a production caller only in a change that carries out the rule of specs#179 (section 8.1), with its two unsettled points left open. Don't
  explain why in `labs`.
- Berni's email address, keys and personal data. Security faults as such may be described in public ("i'm
  not worried about disclosing security bugs"), except those in the files above.

**Not private any more:** the 14 showcase patterns. Berni, December 25: "none of those are private, so we could add them." Notes that call them private are older.
This covers those patterns only. The builds in `~/pattern-evals` that came from the primary loom (`builds.json`, the picked builds, the ratings) hold other people's
information and stay private. The session "Profile patterns and improve performance" is adding the 14 patterns to
`patterns/showcase` and to `deno task bench-pages` on `claude/showcase-patterns-in-the-benchmark`. Don't start the same work.

**This Mac**
- The disk is 96 % full (77 GB free). Below 25 GB, stop building. Prefer GitHub for tests.
- One Rust build at a time, 4 jobs. Never share a cargo target folder between worktrees. Before cargo or deno:
  ```sh
  export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_BUILD_JOBS=4
  export RUSTUP_TOOLCHAIN=1.100.1-aarch64-apple-darwin
  export PATH=/Users/berni/.local/share/mise/installs/deno/2.9.9/bin:$HOME/.rustup/toolchains/$RUSTUP_TOOLCHAIN/bin:$PATH
  export GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=maintenance.auto GIT_CONFIG_VALUE_0=false
  ```
- `/Users/berni/src/labs` is on another branch with someone's files. Make a worktree per change:
  `git -C /Users/berni/src/labs worktree add /Users/berni/src/labs-worktrees/NAME -b BRANCH origin/main`.
- Headless Chrome always gets `--use-mock-keychain --password-store=basic`.
- GitHub allows 5,000 API calls an hour for everybody together. Don't poll in loops.
- `/private/tmp` can vanish at a restart. Copies of what the notes refer to there are in `H/files/`.
- Write plainly: no metaphors, American spelling. Status for Berni is short.

## 4. The complete run

CI on a pull request runs only a selection. The complete run has seven parts on GitHub: Clippy, two Rust
halves (the second also looks for wrongly skipped loads), an upgrade from the live build and back,
TypeScript tests with a real server, and two browser parts.

```sh
python3 $H/bin/start-checks.py --pulls 11186,11250,11297 --parts all          # prints, starts nothing
python3 $H/bin/start-checks.py --pulls 11186,11250,11297 --parts all --push   # starts it
```

I tried the script without `--push` only. It pushes to the branch `claude/checks-on-github`, which is never merged.
Several pull requests are joined with main in the given order; a text conflict ends the run.
`--previous` is the build on Watershed: `193741378f` by the last note. Look at
`gh api 'repos/commonfabric/labs/deployments?per_page=1'` and use what is live.

- Keep at most ten jobs running. The runners are shared.
- Results: `gh api repos/commonfabric/labs/actions/runs/RUN/jobs --jq '.jobs[]|"\(.id) \(.conclusion) \(.name)"'`, then
  `gh api --allow-escape-sequences repos/commonfabric/labs/actions/jobs/JOB/logs > JOB.log`. Search for `test result`, `FAILED`, `panicked at`.
  **Check how many tests ran.** A green job with no test proves nothing, and a job can be red although its tests pass.
- Failures that main has too do not count. The run repeats failed tests on main itself. The list of known ones is in
  `H/checks-on-github.md` under "Known failures that don't count".
- One run for several pull requests saves hours. If it fails, split it.
- The browser module may have at most 655,360 gzip bytes. A change to `exec`, `value`, `abi`, `ir`,
  `verify` or `wasm` names its size before and after.

**Trap:** the job "previous deployment" starts `previous.sh` in the tools folder, so it runs that branch's own copy of `tasks/open-previous-deployment`. A step that a pull request adds to this check does not run there. Run it locally at the head, or name it in `extra`.

## 5. Wrap up: started work that is mostly or entirely done

79 pull requests and one branch: 11 need no complete run (5.1), 63 and the branch need one of 22 joint runs (5.2), and 5 had a question that Berni has answered (5.3).

"Clean" and "conflict" are from a trial merge with main `6d08e76882`. A clean merge can still fail to
compile, because #11200, #11330 and #11361 changed server functions. Get CI on a head that contains
the newest main before each merge.

### 5.0 State of the merges (December 26, 00:45)

- **Main is green again** at 2182be3631 (run 51887261648): #11530 took away the 500 ms rule of #11210 before a press, by Berni's word: "the "changed in the last 0.5s rule" should only count for
  things that have been there for longer. let's just remove it for now and tackle that later." The later version is change 3.10 in the layer plans. Both tests that failed ran there and passed.
- **Merged after that:** #11503, #11496, #11493, #11518, #11485, #11486. Main was green with them (run 51891070182), and with #11528, #11499 and #11484 (6539a8cad4, run 51897075813).
  #11524 followed (359f216d79). Its run 51899891845 is **red, by an unstable test and not by #11524**:
  `harness/cf-harness/tests/clock.rs::t_htest_1_…` measures milliseconds, failed once on a slow runner (78 against 244 ms) and passed in the repeat on the same machine. The next merge starts a new run.
  Earlier, 3ff4916145 was red by `wished_instances::a_chain_through_four_spaces_has_as_many_levels_as_one_in_a_space`; the runs of the commits right after it (1b3a968a8d, 33f533e7d9) are green, but I did not check that they ran this test. Neither is in `flaky.json` yet. The ten that are there have no fix, so main goes red
  now and then without a cause in the merge: see AGENTS.md, "Fixing a flaky test".
- **Ten of the eleven of the joint runs are merged** (main d5fdbeda51, **green** in run 51904542255): #11145, #11156, #11163, #11437, #11510, #11457, #11465, #11505 (documents) and #11297, which brought #11186 and #11250 with it in one commit; those two are closed.
  Main then had exactly the tested code. Tested in 51891261827, 51892281355 and, on #11524, 51900453090. The history of these runs is in `data/PLAN-5.0-joint-runs.md`.
- **How to judge the check with `CF_CHECK_LOADS=1` in `rust 2/2`:** it is red on main too, see "Faults found" in section 6. Compare with main, for example `start-checks.py --pulls <a pull request with documents only> --parts loads`.
  `stores/repeat-own-access.sh` repeats one test 30 times. The message `CF_CHECK_LOADS: admission` in `a_call_needs_the_persons_own_access_to_the_board` came in 3 of 30 repeats on main and in 2 of 30 with the ten.
- **#11532 is merged**: the test `a_wish_waits_for_a_home_that_cannot_open` sends its event again when the server is busy.
- **#11483** was in both joint runs and passed. It only waits for Berni's yes. Take main in only if it has a conflict.
- **#11126 is merged** (ed17a81b76, picture from a web address). specs#170 still waits for Berni, and the code keeps its `SPEC-PENDING` marker until then. No test covers the limit of 30 seconds for a download.
- **#11359, #11364, #11365, #11329 are merged** (main 5fa3b70d34, **green** in run 51912510510): joint run 51904935533 passed (3,504 Rust tests in the second half, both browser parts), except for the two tests that fail on main as well.
- Main 7877c8dd1f, with everything up to #11407, is **green** (run 51928015057). f5e9057905 (#10967) is **red** (run 51928126694): its four new rules TOOL-47 to TOOL-50 had no entry that names their check (`htest_11_this_checkout_passes`). **#11537 is merged** (8a335c2159) and adds them; check that main's run on it is green.
  The second failure in that run, a truncated coverage file of `runtime__shell` in lane 10, has nothing to do with a change.
  **Before you merge a change of the harness specification, run `cargo test -p harness-kit --lib`:** a pull request's run may leave this test out.
- **#11175 is merged** (addresses of the instances of a page, 12.2). `part_lookups::a_part_finds_what_the_viewers_home_offers` failed once in its joint run with the message "admission", and in none of 30 repeats on main and with it (51914718533). By the code it is the comparison of two moments, see section 6.
- **#11407 is merged** (7877c8dd1f, 14.2: a page loads pictures only from its own server). Browser tests repeated together with #11126 (run 51924004259), all passed.
- **#11140** (b3c6d4d41a, a repair on top of 1e20fa00e5): has main 5f1af8037f with #11175, CI green, no open comments, all `space_admin_wire`, `gesture_delivery` and `parts` tests pass locally. Complete run 51921168008 on main 54042479fa: everything passed, except for the two `CF_CHECK_LOADS=1` failures that main has too. Two of its own tests log "Incremental projection disagrees with fresh hydration" with `CF_CHECK_LOADS=1`; its session says that this is the comparison's fault (section 6).
  The repair: a root or a page with a text editor that can show nothing because another space of this server is in use now gets `busy` instead of `Refused` (CLIENT-25), so the browser asks again. Main has this fault for pages with a declared card. The complete run has to be repeated on this head.
  It merges only after **two answers of Berni**: slow updates (up to 2.3 s with 16,384 reads), and clicks that wait for the server on some main pages. See its row in 5.3 and `1140-review.md`.
- **#11528 is merged** (e5af0e768d): 14 showcase patterns are in `patterns/showcase/`, 17 pages in `bench-pages`. #11529 belongs to its session.
  - `patterns/showcase/line-4-is-bruno/main.test.tsx` uses about 99.5% of the compiler's work budget. A pull request that touches `runtime/core/compiler` has to compile it on the merged state. Its own CI does that when main is taken in: look for "Compiled 600 pattern tests." in the log.
  - `bench-pages` opens cuttings, do-you-know-anyone, oat-milk-court, one-paragraph and snowed-at-christmas nearly empty, so their times do not show a page in use.
  - Slowest presses: about 200 ms in line-4-is-bruno, 125 ms in two-sleeves (CI run 51883724481).
  - The review's own handover is on `claude/final-sweep`. That tab has no pull request left.
- **#11484 and #11499 are merged** after that. #11291 and #10952 wait for an answer of Berni, see 5.1.
- **#10967 is merged** (f5e9057905, skills from a registry in the harness; off unless an operator configures the providers).
- **#11527 is merged** (9ac3c01f91): a copy keeps its readers.
- When a draft becomes ready, Cubic reviews it again, and often finds something. **Make a draft ready early, before its complete run.**

### 5.1 No complete run needed

| Order | Pull request | Head | What is left |
|---|---|---|---|
| 1 | #11518 order of a press and the text after it | 3ff4916145 | **Merged** |
| 2 | #11486 finish or dismiss an interrupted leave | 33f533e7d9 | **Merged** |
| 3 | #11485 invitation survives a network failure | 1b3a968a8d | **Merged** |
| 4 | #11493 `cf-collapsible` by keyboard | c0248fdb47 | **Merged** |
| 5 | #11496 component names that draw nothing | e2f9854aa8 | **Merged** |
| 6 | #11484 `cf-message-input` keeps a refused text | a2a81a1f7d | **Merged** |
| 7 | #11505 plan for lookups in filtered lists | 9ee452144c | **Merged** |
| 8 | #11291 where a person pressed | bd8153bc29 | Green, main taken in. **Waits for Berni:** it takes `x` and `y` (place in the window) away from `onPointerMove`, for privacy only, and a pattern can store roughly how long a private name on a button is |
| 9 | #10952 reason of a refused press in the window | 20a3cbb70a | Main taken in; looks good in Chrome. One test in `row-assets.test.ts` (about line 3110) fails because of the change: the message can lie over a value that the next press confirms, and then every press is refused until "Dismiss". **Waits for Berni:** (1) tell the person to dismiss first, (2) take the message away when a press begins and count it, (3) reserve space, so the page moves |
| 10 | #11499 title of a resumed chat room | f9b8daee01 | **Merged** |
| 11 | #10967 skills from a registry in the harness | 7007d401a5 | **Merged** (f5e9057905). Small repairs that follow are in section 6 |

**#11176 is closed**: it is contained in #11200 (96f139eed7).

### 5.2 One complete run each, then merge

Order by what people gain. Rows of one line go into one run.

| Order | Pull requests | Heads | What is left besides the run |
|---|---|---|---|
| 1 | **#11483** a pattern can publish whether a private value exists (SIDE-551, high) | c23fec18f2 | Its leak test, exec tests and Clippy passed (run 51846889858; the job is red only because it expected 2 tests and 11 passed). Out of draft |
| 2 | **#11283, #11326, `claude/role-list-edited`**: a removed person can still press (SIDE-443, high) | b97437730e, 92d76ec1cf, b23ae50360 | Its press tests and Clippy pass, main fails them (51846933652, 51846427077). Merge of the third with #11200 is prepared, not compiled: `claude/role-list-with-11200` b3b08559c1. An independent review, a pull request (text `../af84/pr-role-follows-list.md`), cost figures. `H/af84.md` |
| 3 | #11186, #11250, #11297 a page works while one space is broken | 68495973b3 | **Merged** as one commit, d5fdbeda51 (#11297; the other two are closed) |
| 4 | #11168 the error of a delayed call whose session has ended | 83e2cc99a7 | **Merged** (54042479fa). Complete run 51912251400 passed, except for three failures only with `CF_CHECK_LOADS=1` that main has too; compiled again with main ed17a81b76 (51919901694). Next is #11482 (row 17). It has an older state of this branch and must take main in: five files conflict, and four new tests of #11168 expect `session` where #11482 lets the run go on, so they must change although git shows no conflict. Details in `handover-calls-into-another-space.md`, section "What labs#11482 needs after labs#11168 is merged". (#11163 is **merged**) |
| 5 | #11510, #11437 | | **Merged**. #11144 can follow |
| 6 | **#11490**, then **#11351** a new main page loads its lists; only the pages of one person are computed | 757ef02439, 58d9c96a0c | Conflict in the test `part_lookups.rs`. Rust 2/2 passed except for known failures. Cost of a save at 100 and 10,000 rows. `H/3467.md` |
| 7 | **#11481** load checks | 50c10f1512 | Clean, green. At an older head seven tests failed that nobody compared with main: `t_tgt_15_*` (2), `streaming_journal_reads…`, `t_view_28…`, `a_browser_decodes…`, and two rule tests |
| 8 | **#11434** Homes with private rows take releases again | ecc0699ec4 | Clean. Only coverage is red, from an old baseline: merge main. `H/plan-upgrades.md` 1.1. Complete run with the previous deployment both ways, because the record of a refused release holds a new number. Merge it before #11226; whichever merges second raises `COMPARISON` |
| 9 | **#11443, #11321** defaults of a part; say when a value is not kept | 1be403274e, 673b053748 | #11443 conflicts in `part_lookups.rs`. Nobody read the last merges of main. Text and Clippy: `page-fixes-handover` (section 9) |
| 10 | **#11393, #11387, #11389** 15 to 26 % less work per press | 0973c35907, 71a3715096, 741c1cd78e | Clean, green, agreed. First the fuel question: the same constant twice in a computed argument may give one credit too few in the browser. If the server refuses such an event, repair it before. `H/28400.md` |
| 11 | **#11400, #11402, #11511** spaces open faster; a verifier check | abc7d5b32e, cf79ea0799, 75265775d0 | Clean. Coverage of the first two is red from an old baseline (`store` 4,537 to 4,594): merge main. Comparison of all plans (`deno task compare-row-plans`). `H/28400.md`, `H/3391.md` |
| 12 | **#11187, #11301**, with **#11398** and **#11294** services by name; shown errors; fewer lists per press | 8a12e8392a, c1140dfa7a, 57948b5409, 2bb5383d53 | The first two conflict in `README.md` and `mod.rs`. #11301 directly after #11187. `H/3202.md` |
| 13 | **#11204** a list stays readable when a row it refers to is removed | c68fa8f253 | Clean. Coverage is red. Check with a page that stays open during a deployment, `deno task bench-pages --check`, description. A slower case is known (532 to 623 ms); its repair is `claude/settle-fewer-references`, not measured. `H/3202.md`, item 4 |
| 14 | **#10976, #11448, #11266** row identifiers with time; text index; saves during an import | b057afd398, 709f864b76, 669f297be6 | Clean. #11448: take `claude/text-index-in-turns-next` cbfc255f18. #11266: figures. `H/3417.md` |
| 15 | **#11474, #11477** and **#11047, #11456** | 69c0dd6f54, 95d190fe80; a8e6941b46, 675ceef917 | #11456 conflicts in `gesture_delivery.rs`. `H/aa86.md` |
| 16 | #11359, #11364, #11365, #11329 | | **Merged** |
| 16b | **#11362** rows that another server names | e5f9cfb75b | Agreed in review. Conflict in `directory/remote/tests.rs`: both sides add code, keep both. **Ask Berni first:** a line that the page passes to a card on another server and gets back is no longer the page's own line, and the gain is safety only. Check whether that works on main today; if not, nothing is lost and it can merge after its complete run |
| 16c | **#11408, #11374** | a88c551aa4, d852f06656 | #11408: merge main for the coverage. #11374: nobody read its last merge, 2 open threads. `H/20181.md` |
| 17 | **#11150, #11432**, then **#11482**, then **#11517** a press may tell an agent to act; limits stay after an answer | `claude/press-command-merged` 83332fe371, 3c05601da7, 720dbcb29a, 664a85d23e | #11150 conflicts; its merge is prepared. #11517's CI is red, not read. Close **#11154** when #11482 merges. Berni agreed that waiting work stops when access ends, so #11482 may go on. `H/3391.md` |
| 18 | **#11249, #11280, #11354, #11372** | merged forms: `claude/resolved-11249` 6a17a342c6, `-11280` a8fa6b0ef4, `-11354` 43b1a09044, `-11372` d546c8e979 | Conflicts are resolved there against #11200; Clippy passed, no test ran. Exact commands in `H/20181.md` |
| 19 | **#11192**, **#11453**, **#11441**, **#11460** | 1e541e88fc, 8939255fcf, ade95207f8, 392a4fafaf | #11192, #11441 and #11460 conflict. #11192 has a fault: another person's edit between a refusal and the saved text can close the page (repair in #11492). #11460 waits for the specs commit (8.1). `H/ae90.md` |
| 20 | #11457, #11465 faster lookups and lists, #11503 | | **Merged**. What follows them: `H/3467.md` |
| 21 | #11175 addresses of parts (12.2) | f3afdf8c65 | **Merged**. 12.3 next, with the follow-up about `watchers` in section 6 |
| 22 | From December 26: **#11300** (after #11291), **#11343**, **#11236** then **#11281** | 3e07d02777, 391cdfd2ef, b67e837f18, a16ea6c358 | They let the compiler write new plan forms. First check that the published server contains #11382, so that old tabs load the new module. #11300: conflict in import lines (keep both); its larger CI run failed only on coverage (`exec` +113 lines, `ir` +7), `H/plan-showcase.md` |

### 5.3 Approved by Berni, with conditions

| Pull request | What is left |
|---|---|
| #11145, #11156: homes that stop opening after a list is added | **Merged** |
| #11237 (b7d2ed1dd1): the server compiles refused plans again | **Approved** on December 25, without the rehearsal. Was green before #11200. Take main in, green CI again, take out the line "Still open, so this is a draft", complete run, merge it alone, then look at the release job |
| #11407: pictures from the own server only | **Merged** (7877c8dd1f) |
| #11140 (194ac2e235): a root shows a value of another instance | #11200 is merged in and the conflicts are resolved (December 25, about 21:15). By its session, 495 `space_admin_wire` tests and 236 engine tests pass locally. CI is green. **The complete run passed** at this head (run 51882785457: 5,955 Rust tests, Clippy, previous deployment both ways). Its session, "Removing an instance can lock its whole space", is still working on it: fetch before you push. Still missing: a review of `exec_core/provider.rs`, then Cubic's comments (it is out of draft since about 22:00), merge; SIDE-291 can close then. **Not before Berni answers two questions**: the slow updates (2.3 s at worst, asked by the tab "Row runtime review strategy"), and that every press on a root that shows another instance's value, or only has a place for one, now waits for the server (asked by this tab). Two reviews are done: nothing blocks for correctness, one repair is required, six points need an answer. The list is in `1140-review.md`. After the repair the complete run has to be repeated. The measurement is done: at the limit of 16,384 reads one update of a root takes 2.3 s, and an ordinary page of the same size 5.5 s (row #11348 in section 6), so it does not hold the merge |

### 5.4 Not yours

- **CFS.** The session that moves CFS (repo `commonfabric/cfs`, branch `row-runtime`) works on. Its plan is
  `~/loom-worktrees/row-briefs/PLAN.md`. It also owns labs #11521 (kept for later), #11524 and the gVisor work.
- **#11126** (pictures from a web address): Berni told its session to go on.
- **#11527** (plan text about copies): the session "Explore how group management could work". No longer on hold (section 7, item 1); that session finishes it.

## 6. Started, with work left

Each named note has heads, worktrees and next steps.

**First, without waiting for section 5 or the speed work:** #11226, and compiling and testing the private fix
(both rows are in the second table). Both repair what people may read on main. Then the tables in their order.

**Speed first**

| Work | State | Next step |
|---|---|---|
| **#11348** compose an instance once for each read (1c067359ec, `claude/read-each-reference-once`), SIDE-553 | Directly after #11140, which is not held for it. Today every update composes a linked instance again for each path that leads to it. Conflicts in `compose.rs` and one document. It was written before #11200 and names a limit of 12 levels; that is 16 now. Complete run. Then the same for the engine of roots and editor pages (no code yet). Repeat the measurement after each step | Times from a changed title until the page shows it, on made-up pages with 128, 2,048, 4,096 and 16,384 paths (the last three have 39, 55 and 151 linked instances), release build, busy Mac. Ordinary page: 0.06, 0.66, 1.97 and 5.5 s. Root: 0.05, 0.35, 0.63 and 2.3 s. Log and patch: `pr-11140-update-times.*` in the notes folder (section 9) |
| `claude/typed-field-check` ea79afe6b1 | About 10 lines, never compiled. A typed character takes 255 ms with 10,000 messages; this should save 86 ms | Compile, then the tests in `H/3417.md`. It touches a permission check, so review it well |
| #11534 (`codex/sorted-window`, ports `claude/sorted-window` 717901b5c1, SIDE-532) | Opening a page decodes 1 row instead of 2,001. **Pull request opened by the new agent on December 26** | `H/3417.md`, item 2. Then #11519 (filters, never compiled) builds on it |
| #11470, #11480, #11243 | Labels of absent and withheld wishes; rules find what the main page offers | After #11393, in this order. #11243 not before #11480. `H/3235.md`, `H/ac83.md` |
| #11373 open a page without receiving its plans again | Green, 11 threads | Read the browser part, then question 16 |
| #11509, `claude/keep-append-position`, `claude/one-change-entry` | Measured in part. For the last: with 6 indexes, adding 20 rows takes 21.9 instead of 27.2 ms and the file is 29 % smaller; with 1 index there is no gain | `H/3467.md`, `H/3417.md` |
| Rows for short lists (#11512, then step 1) | #11512 is green; step 1 has no code | `H/a7a2.md` |
| Fewer rows read per change (`claude/keep-view-results`, `claude/caret-reads-one-row`) | **Don't merge the caret change:** in its two label tests a reader gets a text they may not see | `H/a078.md` |
| #11217, #11494, #11497, #11479, #11506 saves during slow reads | #11506 never compiled to the end | `H/a628.md` |
| #11320, #11318, `claude/tab-list-changes`, `claude/keep-a-lost-answer` | One compile error (E0521), probably in `exec/src/client/waiting.rs` | `H/aa86.md` |

**Repairs and features**

| Work | State | Next step |
|---|---|---|
| #11165 a withheld field withholds only itself (1.5) | Joined with #11200 in draft #11515. Four tests fail there, and it has to be settled whether a session that reads for the owner may find the owner's text through a lookup | Take main in as `H/plan-showcase.md` says under "Item 29 joined with #11200" (one conflict instead of six). Not before December 26, and only when the published server contains #11382. **Do not merge before the repair of top/5046 and the second repair linked from that Topic are on main** (order: #11524, top/5046, #11531, then the second one; it may land together with #11165). The reasons stay in the Topics, not in labs. #11336, SIDE-437, 1.6, and closing #11386 and #11515 wait with it. Complete run, and a check in Chrome with two people. Then SIDE-437 (`claude/first-text`, its tests have never run), then #11336, then 1.6 |
| #11226 stricter labels; closes a privacy gap | Conflicts; one part not written | `H/plan-upgrades.md` 1.2. Then #11257 and `claude/save-after-removal` |
| #11535 (`codex/branch-page-declared-fields`) | **Pull request opened by the new agent on December 26**, from the local `claude/branch-page-declared-fields` | `H/plan-upgrades.md` section 6. Berni allowed the push (8.1). The two other local branches stay unpushed |
| `claude/keep-the-cut-of-a-load` 3acc991f7c (SIDE-537) | Never compiled | `H/ac83.md`, section 2. Then SIDE-310, #11303 |
| #11144 buttons with values per tab | Conflict in `compose.rs`, one compile repair named | `H/browser-buttons.md` |
| #11296, #11317, #11371, #11405, #11295, #11309, #11316 | Conflicts, or red. Berni agreed that #11316 may refuse saves that are accepted today, if the message says why | `page-fixes-handover` (section 9) |
| #11161, #11063, #11064, #11068, #11251, #11254, #11342 (rules and time) | No handover; the session hit its limit. #11161 needs a conflict resolved and a complete run. #11064 waits for specs#165 | `../rules-and-time-notes/` |
| #11260, #11270, #11513, #11314, #11337, #11339, #11347, #11426 | Mostly red or not measured | `H/3202.md` |
| #11248, #11516, #11492, #11184, #11451, #11462, #11472 | Order in the note | `H/ae90.md` |
| #11298, #11325, `claude/change-a-lent-list` | The first two were held for #11200 | `H/aa86.md` |
| #11166, #11207 | Merge main; #11207 conflicts | `handover-calls-into-another-space.md` (section 9) |
| #11238, #11245, #11247, #11322, #11357, #11409, #11367, #11353, #11356, #11358, #11360, #11282, #11346, #11375 | Conditions differ | `H/20181.md` |
| #10985, #11263, #11310, #11312, `claude/readers-at-the-write-test`, `claude/group-readers-test` | Labels of stored values, groups | `H/af84.md` |
| #11164 clients learn no position of a space | Conflicts with main in ten files | Missing: the tests of #11239, a measurement of slow lines, and Berni's answer to question 18 in `H/plan-upgrades.md`. See 1.6 there |
| `claude/replacement-after-recompile`, `claude/recompile-for-marked-changes` and others of the upgrade work | | `H/plan-upgrades.md` 1.8 and 1.9 |
| #11336, #11410, stored file, new field | #11336 waits for #11165. #11410 waits for change 12.7, parts b and c. Stored file: nine files conflict; compare the fault with main first. New field: probably repaired by #10901, only a check is left | `H/plan-showcase.md` |
| #11449, #11242, `claude/group-with-map`, `claude/parse-mail-message`, SIDE-243, 312, 327 | #11242: the pull request's head is replaced by `claude/optional-arguments-simple-rule` | `H/3235.md` |
| #11311 a tab's choice after a lost connection | Five own tests fail. Berni approved the merge once they are repaired and it is reviewed | `H/3467.md`, item 12 |
| #11468 WebKit tests where WebKit is installed | Berni agreed: no download on this Mac. CI already runs the pinned WebKit (run 51845124049) | Run its device-key test on GitHub |
| FabriChat's "Shared pieces" and "Attach a piece" | Nobody can add a piece | Section 6.1 |
| #11212, #11214, #11216, #11431, #11011, #11328, #11459, #11514 | | Search the number in `H/*.md` |

**No note names what is left for these.** Read the description, then decide: #10898, #11093, #11228, #11234, #11246,
#11383, #11388, #11395, #11489, #11491, #11501. #10970 is a design that waits.
  **#11381 (49613b35a5) and #11378 (df5f07453c) are merged.** Joint run 51920037582 passed, except for the two `CF_CHECK_LOADS=1` failures that main has too. SIDE-135, SIDE-137 and SIDE-359 can close.
  **#11383** (3c26cc87fe, wished lists of records) is green and answered too, but **waits for Berni:** a pattern with a wished list of records, such as FabriChat's manager, gets a new plan that does not fit its stored lock. Installed pages go on as today and automatic followers get the update,
  but until the owner saves the pattern once with `--update-lock`, a branch with an older save cannot be merged, the shell cannot create a room from such an unpublished pattern, and #11237 could not replace the plan. The other way is a repair first: the compiler accepts the stored lock of such a plan (size unknown).
  It makes a wished list no stored collection, so look again at the first fault in the list below (`includes` on a wished list) once it is merged. Details: `stop-reloading-patterns.md`.

**Close when their condition is met:** (#11455 and #11495 are closed, their branches stay) #11515 (after #11165 takes it over), #11386 (after #11165),
#11154 (after #11482), #11289 (older form of #11347).

**Older pull requests.** About 60 open ones of `seefeldb` have numbers below 10898. Many are prototypes from before the
current runtime. Make Berni a list with one line each and a proposal. Close none without their yes. Exceptions with a purpose:
#10814 and #10846 are proof work for the CFC kernel; #11460 carries the same rule as #10846.

**Faults found while finishing, with no pull request yet:**
- A handler that calls `s.wished.includes(other)`, `some`, `find` or `findLast` with a reference that is never optional compiles, although the list comes from a wish. By reading, `RowResolve` then looks
  in the pattern's own table, where wished rows are not, so the answer is probably always "not there" (not run). First write the test. Best: make it answer correctly.
  To refuse it when compiling, as for other reads of a wished list, takes away code that compiles today, so ask Berni first. #11503 leaves this as it is on main.
- A person's role that comes through a reference can end at a set time. By reading (two sessions), no page counts that time, so an open page keeps showing the value until the next update.
  This holds on main for ordinary pages too, and #11140 does not change it. First write the test, then add the end of the role to `ProviderExpiry` / `demand.expiry` (`provider.rs:953` of #11140).
- A page that shows one value of another instance also reads references that it never shows (`provider.rs:1996-2078` of #11140). See `1140-review.md`; belongs next to #11348.
- After #10967 (`runtime/core/harness/skills`), small repairs: raise the limits to about 256 files and 16 MiB, because some very popular skills are refused (`remote.rs:21-22`); let `acquire_skill` take skills with
  `disable-model-invocation: true`, because the person has asked for them (`registry.rs:241-254`), and check whether refusing `user-invocable: false` is backwards; an unknown skill gives `authority` in place of
  `not-found` (`lib.rs:350-352`); `docs/plans/reviewed-skills.md` still describes the old way. The test with the real `runsc` returns early in CI, so run it once where `runsc` is installed.
- **With `CF_CHECK_LOADS=1`, pages on main differ from the same page computed from scratch** (run 51897860081, job 160454221995; server library and `space_admin_wire`). Failing: `a_page_keeps_the_private_text_of_a_conditional_editor_from_other_readers`,
  `a_short_fence_does_not_end_a_run`, `a_writer_does_not_wait_until_a_rule_of_the_same_space_can_run`, `rules_of_two_spaces_that_read_each_other_stop`, `a_called_verb_can_create_an_instance_that_calls_back`,
  `a_host_shows_an_application_that_keeps_a_card_of_a_removed_pattern`. Others pass but log "Incremental projection disagrees with fresh hydration" (`a_handler_reads_a_card_beyond_…`, `a_guard_can_replace_…`, `a_busy_space_between_…`), and the names differ
  from run to run. Some may be faults of the comparison (`H/a078.md`: `same_changes` compares numbers of a temporary dictionary); nobody has separated these from pages that are really wrong. The ordinary tests pass.
  Best start: `a_handler_reads_a_card_beyond_the_bound_of_its_session` fails almost every time on main (2 of 3 and 4 of 4 runs locally), with both messages: the page that the engine updates differs from a new one, and a full read of the view in the other space is refused where the narrow read is not (`window.rs:195`).
  The message `CF_CHECK_LOADS: admission` (`window.rs:206`) is probably a fault of the comparison: `compute` gives nothing if a space that the page depends on is in `busy_sources` (`directory/application/subscription.rs:563`), and another thread can take that space between the two computations. Repair: compare only if `busy_sources` is the same for both, as #11510 does for events.
  "Incremental projection disagrees with fresh hydration" has a like cause, at least in the tests of #11140, by its session (both sides printed, three of five read): the server reads the other space twice in one turn; if that space publishes a new version in between, the second read answers `syncing`, so the comparison lacks the value or its label while the page is right.
- After #11175, for change 12.3 and before a client asks for `parts`: in `exec_core/mounts.rs`, `watchers` answers "nobody" when the label of the instance cannot be read from the store, because `roots.sees` turns the error into false.
  It should answer "unknown", so that the page asks first. The session "Stop patterns from leaking data through the page" has the detail.
- **A page that may stay refused:** #11140 answers `busy` when a space of the same server is in use. Neither ordinary pages nor roots count two related cases as in use: a card on another server whose values have not arrived yet, and a card whose space could not be opened. Read in the code, not tested.
  First write a test with a page that shows nothing without that value: does it recover by itself?
- **A test that hangs, cause unknown, nobody has it:** `gesture_delivery::rows_over_the_rate_are_asked_for_when_the_next_interval_starts` sometimes hangs for an hour and then fails, on main too (2 of 6 runs of the whole program at 6d08e76882; alone it passed 30 of 30).
  Find out first whether the test or the server waits for ever: a server that never asks again would be a fault that people meet.

### 6.1 FabriChat's shared pieces

Berni, December 25: "no, let's keep that visible and tell me here what is missing for those to work. they were added specifically to
make sure we're not backing ourselves in a corner in the design and that it doesn't work anymore is a failure of that process".
**Do not hide them; make them work.** What the review session found on main 6d08e76882 (I did not check it):

- No handler in `patterns/system/fabrichat` adds a row to `cards`. Choosing, sending and pinning a card exist.
- "Shared pieces" shows `attachments: Members<Attachment>`. Only tests and workloads write rows of a `Members` input (SIDE-517), and
  `inputs.rs` accepts only an empty list for it.
- A handler can store a shared piece: a trial pattern with `share({ item: InstanceRef<Attachment> })` that pushes `{ item, title }`
  passes in `cf test`, and a second member sees the card. Not tested: a piece from another space, and pressing its verb.
- The browser test takes its cards from made-up data (`base/pattern-language/fabrichat/conversation.ts`), so it passes although nobody can add one.

Suggested change: one stored list for both places, a verb that adds and one that removes a piece, a picker over the person's own pieces in
Home, and a browser test that starts with an empty room.

## 7. Planned and not started

**How much:** the layer plans are by far the most. Of 117 rows in their order table (steps 0 to 7), about 94 have no code yet; one of them stands for the seven group
changes 16.3 to 16.9. By step: step 0 has 6, step 1 has 9, step 2 has 17, step 3 has 13, step 4 has 15, step 5 has 13, step 6 has 13, step 7 has 8. Another 17 rows are marked "Later"
and wait for a need. Beside them: 14 steps of the language plan are not ticked (several are partly built), 8 items for updating patterns, and about 25 showcase items.
Nobody has estimated the time.

**Not started in steps 0 and 1:** 9.1, 9.10, 15.1 with 11.1, 15.7, the trial of 5.11; 7.5, 11.2, 11.3, 11.4, 11.5a, 11.6a, 11.11, 10.1, 16.1 with 16.2. 15.2 is specification work.
Most of them wait for nothing, so they are the place to begin. **Merged already although the table lists them:** 1.7 (#11230). **Partly merged:** 6.7 (#11239), 8.2 (#11178).
I matched changes with pull requests by number, title and notes. Search again before you build one.

1. **The runtime layers:** `docs/plans/runtime-layers/README.md` on main (and `#11539`, branch `claude/plans-second-look`, which adds the second-review findings to `docs/plans/runtime-layers/`; until `#11539` is merged, read the plans from `claude/plans-second-look`, and verify each finding before building since they came from code reading): 16 plans, steps 0 to 7, with what each needs.
   Take the changes in that order. Search open pull requests for the change number first.
   - **Order & additions (`#11539`):** `3.8` (a release through a call) moved from "Later" into **step 6**, and `9.5` (files) now needs it (otherwise a stored value passed to another space reads "Not shown to you" once `2.4` lands). **New changes:** `1.9`, `1.10`, `1.11`, `2.6`, `3.11`, `4.7`, `5.12`, `7.7`, `8.12`, `13.11`, `14.5`, `15.8` (`14.5` and `15.8` wait for nothing; `4.7` comes after `13.1` since both edit `state.rs`). **Expanded changes (re-read before building):** `1.3`, `2.2`, `6.7`, `8.7`, `8.11`, `9.2`, `9.8`, `10.4`, `10.5`, `11.8`, `15.3` (`6.7` additions: `cf agent` accepts a session acting for a person, and a failed run records why).
   - **Invitations & pattern source labels (Dec 26, "Drop the check"):** Nobody is refused an invitation because of the label of a pattern's source (replaces part of the Dec 22 rulings; updates `11.8` and `11.10`). The label decides when somebody reads. What a restricted revision writes carries a clause naming the revision — that clause needs its text in the CFC specification (specs PR D in plan 15) before building `11.8`. A save, merge, follow, or restore that would close a pattern for somebody who can open it still needs a release.
   - **Copies that left a space:** Berni decided on December 25 at 21:12 ("Yes, keeps it") that Dan can still read a copy of a note that only Dan may read,
     if Dan saved it in their own Home before leaving the space. The space itself gives Dan no answer after that. This replaces an earlier "no" of 21:01.
     So changes 9.5, 15.3 and the read part of 10.5 are no longer on hold. #11527 is merged; build them from its text: the role in the space stays beside the label.
     specs#173 has to change: its table in §8.12.5 adds the space to every declared label, which would close the copy.
     For offers to a Home, Berni decided: "Offers: write only, but they can contain instance refs back to something mallory could read and by convention that's where results could be written."
2. **Embedding:** 12.1, then 12.3, 12.4 and 12.5; **this work is the new agent's** (Berni, December 26). 12.1 builds on #11192 and #11248. Only the first step of 12.3 can start earlier: the repair of `watchers` (section 6), in both engines, with a test in each.
   12.3: the page subscribes to every part over its one session, with no branch for another space or server; the server answers "not supported yet" for an instance on another server until 12.6. 12.6 (the page's server passes the messages on, and neither evaluates nor stores the view; also covers how uploads, downloads, and guest files reach the other server) needs 9.6, and first settle how the other server checks event signatures, which are bound to the session with the page's server (CONN-26).
   #11536 is merged, so `docs/plans/runtime-layers/12-embedding.md` on main has the updated plan text. Findings are in the notes of `embedding-state-2026-12-25.md` and `transclusion-design.md` (section 9).
3. **Language and runtime features:** `docs/plans/language-and-runtime-features.md` on main. Not ticked: steps 1, 3, 4, 6 to 10, 16 to 18, 20, 22 and 25.
   Parts of several are built, so compare with main. Step 10 waits for a ruling.
4. **Show changes at once:** `docs/plans/show-changes-at-once.md` on main; `H/a7a2.md`.
5. **FabriChat's speed:** the order of kept rows and kept results is open until the measurement in `H/a078.md` has run.
   Design: `../directory-path-kept-state.md`. Also `docs/plans/showcase-runtime-gaps/latency.md` on `claude/showcase-runtime-plan`.
6. **Updating patterns:** `H/plan-upgrades.md`, section 2 (8 items).
7. **Showcase gaps:** `H/plan-showcase.md`, section 2. Berni or a second agent confirms in Chrome, not the builder.
8. **Groups** (a space can be open to a group, and whoever joins the group gets in): `H/plan-groups.md` has the nine changes with sizes, about 4,400 new lines by estimate, and what each waits for. Nothing is built.
   16.1 and 16.2 can start now. The first version that people can use is 16.4 with 16.5, and these wait for changes of plans 2, 3 and 10. #11527 is merged. Specification G is not finished.
9. **Intention engine:** `docs/plans/intention-engine.md` on main; items 2 and 4 with change 6.7, item 7 with rules and time. CFS #13702 waits for Berni.
10. **Findings of the review:** 659 open (54 high, 312 medium, 353 low) in
    `/Users/berni/src/labs/.claude/worktrees/row-runtime-review-strategy-413f72/tmp/row-review/` (`REPORT.md`, `rows/*.jsonl`, `checks.json` wins).
    High ones first, medium and low after the speed work. If the folder is not there, look with `git worktree list`.
11. **Approved handover from `top/4662` & `top/4900` (Berni, 2026-12-30 — `#11720` MERGED `a80fd9d437`; `#11719` & `#11722` CI+Cubic green, fixing parked read-only `current_metadata` check):**
    - **11a. Remove `RULING-PENDING(SHARE-3)` — allow `Role::Owner` in invitation links (Small, PR `#11719` — CI+Cubic green, 1-line parked-read `current_metadata` fix queued):** `runtime/core/store/src/invitations/mod.rs:244` (`InvitationRole`), codec/server/CLI validation, `docs/specs/compiled-row-runtime/23-sharing-and-invitations.md` (`SHARE-3`/`T-SHARE-3`), `decisions.md`/`README.md`, `cf space invite`/`cf-access`/`check-ruling-markers`, plus store/server/CLI tests.
    - **11b. ~~Export owner-registered `resources` provider from `patterns/system/home` for `Wish`~~ (MERGED `#11720` `a80fd9d437`!):** `patterns/system/home/` (`main.tsx`, `model.ts`, `cards.tsx`, `saved-pieces.ts`) — owner-registered provider slot + `RequiresOwner` setter/clearer verb so shared looms can `Wish<InstanceRef<ResourceProvider>, "home", "resources">` with zero per-space `connect` step, plus two-principal `cf test` verification and upgrade/lock checks.
    - **11c. Enable `PerUser` directory indexing for handler `RowSeek` + sorted/filtered view windows (~200–350 LOC + index upgrade, PR `#11722` — CI+Cubic green, 3 rows read / 110–140 steps on 10k rows; 1-line parked-read `current_metadata` fix queued):** Replace `WHERE part=0` partial indexes with `(owner, part, ...)`-inclusive indexes (with upgrade dropping & recreating existing `WHERE part=0` indexes), thread `(owner, partition)` across `store` (`schema/plan.rs`, `binding/rows.rs`, `binding/groups.rs`, `PageKey`), relax `Scope::PerSpace` to `PerSpace | PerUser` in `verify/src/plan/lookup.rs`, `exec/src/eval/{indexed.rs,query.rs}`, and `server/src/{exec_core/,directory/application/}`. Strict security invariants: always filter by BOTH `owner` AND `part`, never query unscoped base indexes or `MemoryImage::OrderedIndex` for `PerUser`, keep cross-user caches (`Worlds::window_row`, `ReleasedPage`, `cursor::Pages::public_page`) owner-checked or `PerSpace`-only; add two-principal isolation, `CF_CHECK_LOADS=1`, upgrade, and 10k+ row bounded-read scale tests.
12. **Approved follow-up from `top/4662`: Kernel `Caveat` / untrusted-text tainting for connector & standing-share rows (Berni, 2026-12-30 — queued as top priority for next free Codex slot):**
    - Personal connector stores (`cf-calendar-store`, `cf-mail-store`, `cf-messages-store`, etc.) and standing shares (`StandingSheet`) cannot currently attach a kernel-enforced untrusted-text / prompt-injection caveat (`Caveat(prompt-injection-risk-unscreened)`), because `runtime/core/kernel/src/lib.rs` has no `Caveat` atom yet (`docs/specs/compiled-row-runtime/08-labels-and-policy.md:1484`, `specs#170` & `specs#173`). Without it, counterparty text in a user's own store or share currently lands in the agent harness (`runtime/core/harness/cf-harness/src/worker.rs:726-746`) as `PromptRole::Context` instead of `PromptRole::Quote` / prompt-injection-tainted material.
    - Design and implement across:
      1. `runtime/core/kernel/` (`Atom::Caveat` / spec-conforming taint representation + display/model ceiling handling per CFC §8.10.6 / §10.1 / `specs#170` & `specs#173`, following `docs/development/cfc-spec-correspondence.md` and `deno task check-cfc-correspondence`),
      2. `runtime/core/compiler/` + `base/pattern-language/` (authoring support for `CfcCaveatAtom` / untrusted-text fields on patterns), and
      3. `runtime/core/harness/` (quoting/delimiting caveat-bearing and connector-ingested fields even when the acting user owns the store or share).
    - **Orthogonality invariant (Berni, Dec 30):** `StandingSheet` deliberately allows both `AuthoredFor` (`AuthoredForCurrentUser`) and `AuthoredBy`; untrusted-text tainting must be orthogonal to direct vs delegated authorship.

## 8. Questions for Berni

### 8.1 Answered on December 25 at 21:01

Berni typed "questions: agreed with everything except: …" under a table with recommendations. I read both in the transcript.

| No. | Question | Answer |
|---|---|---|
| 1 | Refuse a new card if a field that needs proof of its author is filled in without it? | Yes. The rest of SIDE-223 may go on (`H/59643.md`) |
| 2 | Does an agent's waiting work stop when its access ends? | Yes |
| 3 | Hide FabriChat's shared pieces? | **No.** See 6.1 |
| 4, in part | specs#158 (one press releases what it showed) | "yes". Merged as 7b2a7018cf |
| 4, in part | specs#157 and specs#164 | "approve 164, merge 157 and 164". Work in labs may treat both rules as decided. See below |
| 5 | #11237 without a rehearsal on a copy of the Topics board? | Yes |
| 9 | #11407 after its complete run? | Yes |
| 11 | #11311 once its failing tests are repaired? | Yes |
| 12 | Comment on mathpirate's specs#64 and #50? | "please have an agent do it". Done, as the review session reports |
| 13 | WebKit download for #11468? | Not needed; GitHub runs it |
| 17 | May #11316 refuse some saves that are accepted today? | Yes, if the message says why |
| 19 | Can Dan still read the copy in their own Home after leaving a space? (asked again, answered at 21:12) | "Yes, keeps it". See section 7, item 1 |
| 7 | Are the showcase patterns private? | "none of those are private, so we could add them." |
| 8, 10, 15 | May the new agent merge? | "yes, the new agent can merge finished work if the builder agents don't already do it". This covers #11145, #11156 and #11140 once their conditions in 5.3 are met |
| 14, in part | May `claude/branch-page-declared-fields` be pushed to the public repository, with a pull request, once it compiles and its test fails without it? | "count that as a yes" |
| Embedding, December 26 | "why is loading from other spaces special, i thought we treat spaces and peer servers are the same (i'm ok proxying through this from other servers, to make CSP easier)?" | So: spaces and connected servers are treated alike, and a page may reach another server through its own server. `connect-src 'self'` stays. Berni also said that the agent that follows this plan does 12.1 to 12.6 ("leave it to them") |
| Invitations & source labels, December 26 | Refuse an invitation because of a pattern's source label? | **"Drop the check."** Nobody is refused an invitation due to a pattern's source label (replaces part of Dec 22 rulings; updates `11.8` & `11.10`). The label decides at read time; writes by a restricted revision carry a clause naming the revision (needs CFC spec PR D in plan 15 before `11.8`). A save, merge, follow, or restore that would close a pattern for someone who can open it still needs a release. |
| 20 (`#11483`), December 26 | Merge `#11483` (nullable-column private lookup leak, SIDE-551)? | **Yes.** Merged as `7189613415`. |
| `top/4662` & `top/4900`, December 30 | Three approved labs changes: (1) remove `RULING-PENDING(SHARE-3)` to allow `Role::Owner` in invitation links; (2) export owner-registered `resources` provider from `patterns/system/home` for `Wish`; (3) enable `PerUser` directory indexing for handler `RowSeek` + sorted/filtered view windows. | **Approved (Berni, 2026-12-30).** Queued in section 7 item 11 for next open Codex slot (**W97**). |
| 16 in the upgrade list | Homes made in the browser: automatic updates without asking? | "no need to ask, but either way go with what is simpler" |

**specs#157 and #164** sit on a stack of about 18 other pull requests (the Rust translation, about #141 to #155). About those Berni said: "let's keep the PRs open
but continue work assuming they'll eventually be merged. they look right, but i want to be really sure and take my time here." Nobody merges those. The two approved
rules go to the specs repository's main through two separate pull requests; the session "Profile patterns and improve performance" prepares and merges them. Leave
that to it. **#11460 lands and not #10846**, which stays open with the proofs. #11460 can merge as soon
as the rule is on the specs main: resolve its conflict, renew the specification snapshot from the merged specs commit, and drop its SPEC-PENDING marker.
**Both rules are there now:** 71b24bc7 (specs#178, the rule of #157) and 1ff59ebb071a8ddef9c63242c665c6cf914189f7 (specs#179, the rule of #164: an approval covers what the
approved function read). Take the snapshot for #11460 from 1ff59ebb. The labs work for the rule of #164 can be planned. Two points are not settled by any text, and
the labs work must not decide them silently: §5.3.5 does not say how former declared clauses count (§8.12.7 route 4, specs#162), and the trust gate in §8.9.1 does not say
how own reads and context pass through it.

### 8.2 Open

Never record your own conclusion as Berni's decision.

| No. | Question | Recommendation | Blocks |
|---|---|---|---|
| 4 | Merge specs#169 (a direct command can stay with a stored text)? | Yes | #11150 lands with a marker until then |
| 6 | What does "me or the team" mean in a list's readers? ("me" alone is decided: the current user) | | Second release of group labels |
| 14 | May `claude/rule-of-the-last-version` and `claude/keep-deleted-fields` be pushed? | Ask after #11226 is merged | Section 3, Private |
| 16 | #11373: private plan text stays in browser storage; a false server learns hashes of kept plans; an older build leaves plans longer. Acceptable? | Read first | #11373 |
| 18 | Daily limits of 5,000 paid requests a space for people and 1,000 for chains that nobody started (the coordinator's numbers). Right? | | #11513 |
| 21 (`#11539`) | Deleting a row that has a field for a trusted action (`TrustedActionWrite`): require the declared press (plan 13.2 assumed), or treat deletion as an ordinary write? | Require press (`13.2` assumed) | Plan 13 (`13.2`) |
| 22 (`#11539`) | `runtime/agent-browsing/` custom label & consent rules (from 2026-12-21): keep until `8.7` and `8.8` land (assumed), or drop with `8.7` so kernel + standing instructions decide? | Keep until `8.7`+`8.8` (assumed) | Plan 8 (`8.7`, `8.8`) |

The upgrade work has its own list in `H/plan-upgrades.md`, section 3. Its 16 and 17 are answered above; 3 to 11, 13 to 15 and 18 are open.
specs#173 waits for its numbers 13 and 14, and for the change in section 7, item 1. #11321 merges before or together with #11316.
The showcase work has three in `H/plan-showcase.md`, section 3.
`claude/child-session-state-66b773` (findings 8 and 10) waits for Berni's word before its pull request.

Tell Berni also: when a server with #11475 is live; and that some paused Claude tabs still have "Auto-fix" on for their pull requests, so they can push to them.
That is at least #11144. Fetch a branch before you push to it.

## 9. Where things are

| What | Where |
|---|---|
| Upgrades; background conversion | `H/plan-upgrades.md`; `H/plan-upgrades-background-conversion.md` |
| Showcase | `H/plan-showcase.md` |
| Helper notes | `H/*.md`. Those of 16:00 are older than this file. `coordination.md` has orders between pull requests (section 3) |
| Rules, known failures, numbers already taken | `../shared.md`. Next free: render command 17, Limit code 10, SIDE-553, SHOW-69 |
| Running log with Berni's answers | `../questions-for-berni.md` (long); `/Users/berni/pattern-evals/showcase-gaps/answers-2026-12-25.md` |
| Review of the runtime | `docs/plans/row-runtime-review-handover.md` on branch `claude/final-sweep`; copy `H/data/review-handover.md` |
| `page-fixes-handover` | `docs/plans/page-fixes-handover.md` on branch `claude/page-fixes-handover` |
| Agent tools | `handover/HANDOVER.md` on branch `claude/agent-tools-handover` |
| Showcase, older | `docs/plans/showcase-runtime-gaps/` on branch `claude/showcase-runtime-plan` |
| Calls into another space | `~/Library/Application Support/Claude/side-session-notes/local_de43de02-a1ff-4e92-b720-336667b9407c/` |
| Embedding, `embedding-state-2026-12-25.md` | `~/Library/Application Support/Claude/side-session-notes/local_c667f0a3-3707-4f39-93b7-487c0ad06150/` |
| Groups, intention engine | `~/Library/Application Support/Claude/side-session-notes/local_5ea3b2d1*/` |
| Prepared descriptions, scripts, the old queue | `H/files/`. The queue scripts there use paths in `/private/tmp`; use `H/bin/start-checks.py` instead |
| Pull request states, trial merges, logs of finished runs | `H/data/prs.tsv`, `H/data/conflicts.txt`, `H/data/logs/` |

Paths with `../` start at H. To read a file on a branch: `git -C /Users/berni/src/labs fetch origin BRANCH`, then
`git -C /Users/berni/src/labs show FETCH_HEAD:PATH`.

**Words in the notes.** "24741" is the review session, "aab02" the helper that ordered runs, "main" or "3263" the
coordinator. The other numbers (3202, 3467, af84 …) are names of sessions or helpers, one note each. All of them have
stopped. Where a note says "ask" or "tell" one of them, nobody answers: decide yourself, or ask Berni if it is theirs to decide.
