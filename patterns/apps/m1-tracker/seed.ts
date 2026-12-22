/**
 * Inline canonical seed data for the Artifacts M1 Project Tracker (v2).
 *
 * Stored as scalar TSV strings so `seedM1DefaultsHandler` parses each table
 * directly into SQLite rows with minimal compile-time heap sites.
 */

export function seedStepsTsv(): string {
  return (
    "m0-baseline\tm0\t1\tpassing-live\tcfs#12514,cfs#12816,cfs#13002\tM0 22-check Japan trip baseline\tSingle-instance end-to-end Japan trip artifact: ask, change by asking, Lois/ryokan/airline arrivals, reopen, checklist ID survival.\tRun 6b (12/16): 20/22 passed, 0 M1 regressions, lois-3 passed 3/3; scorer fixes landed in cfs#13002.\n" +
    "s1-01\ts1\t1\tpassing-live\t\tAsk, and open it\tOne sentence in the pill ends with a plan built on the calendar hold, which opens from the answer.\tProven in M0 live runs.\n" +
    "s1-02\ts1\t2\tpassing-live\t\tChange it by asking\tA change asked in the pill with the plan open lands in that plan and says where it came from.\tProven in M0 live runs.\n" +
    "s1-03\ts1\t3\tpassing-live\tcfs#12816\tMessages change it\tLois's texts, ryokan mail, and airline mail each change the plan unasked, naming their source.\tProven in M0 Run 4 (22/22) and Run 6b (lois-3 3/3).\n" +
    "s1-04\ts1\t4\tpassing-live\t\tFind it again\tThe plan is among Clark's looms with every change still in it.\tProven in M0; desktop manual reopen tracked alongside Step 15.\n" +
    "s1-05\ts1\t5\tmerged\tcfs#12460,labs#10586,cfs#12945\tChange it by chatting\tIn the plan's loom Clark tells Weaver 'move Nara to the 16th'; the plan changes and chat confirms.\tLoom chat door merged; verify live in 2-instance Story 1 run.\n" +
    "s1-06\ts1\t6\tmerged\tcfs#12664,cfs#12648,cfs#12665,labs#10596\tShare it\tClark shares the loom with Lois; sharing screen warns of private data; Lois sees the page and her ticks/notes sync.\tPiece-is-truth write path, tick/note preservation, and labs#10596 merged; 2-instance runner in cfs#13016.\n" +
    "s1-07\ts1\t7\tmerged\tcfs#12512,cfs#12794,cfs#12977\tLois's side takes it up\tWhen Lois opens the plan, her service gains a standing want for it, which she can see and remove.\tHost-filed standing want, participant binding, and S8 first-deploy gating merged; needs 2-instance live run.\n" +
    "s1-08\ts1\t8\tmerged\tcfs#12794,cfs#12837,cfs#12977,cfs#12852\tNews only Lois received\tTea house confirms ceremony to Lois alone; her agent reads the live piece, writes under pinned hash, and Clark sees it.\tRig (#12837) and S8 write-time toldLooms (#12977) merged; watch R3/G1 x SHARED_ARTIFACT overlap on cfs#12852.\n" +
    "s1-09\ts1\t9\tmerged\tcfs#12511,cfs#12817,cfs#12837\tOne message, two agents\tA mail to both moves ryokan check-in; second agent's pinned write gives up, rereads, sees change, stops.\tPinned setsrc, real-toolshed contract (35/35), and 2-instance rig (#12837) merged; awaiting Rung 4 run.\n" +
    "s1-10\ts1\t10\tmerged\tcfs#12449,cfs#12664,labs#10573\tTwo changes at once\tLois asks Weaver for dinner on the 17th while Clark's agent writes airline news; retry lands both.\tTable-top & pinned retry merged; needs 2-instance live run.\n" +
    "s1-11\ts1\t11\topen-pr\tcfs#12852\tSomething private lands\tAirline mail to Clark alone lands on the shared plan under default sharing want without holding back.\tRelease-by-stance R3/G1 in cfs#12852; open overlap question with SHARED_ARTIFACT.\n" +
    "s1-12\ts1\t12\topen-pr\tcfs#12852\tA guard holds\tClark's guard keeps Lois's birthday dinner off the shared plan; confirmation arrives only as Clark's suggestion.\tG1 guard enforcement in cfs#12852.\n" +
    "s1-13\ts1\t13\tmerged\tcfs#12837,cfs#13016\tA message in the loom's chat\tLois writes in the loom's FabriChat that she booked the 10:00 slot; the plan updates.\tProbe 5 FabriChat helper merged in cfs#12837; wired into Story 1 runner.\n" +
    "s1-14\ts1\t14\tmerged\tcfs#12663,cfs#12795\tWhat changed\tChangelog lists every change in order with actor and prompt, without quoting private mail.\tChangelog shell and service half merged; needs 2-instance live verification.\n" +
    "s1-15\ts1\t15\topen-pr\tcfs#12837,cfs#12975,cfs#13016\tFind it again, both sides\tBoth leave and reopen the plan; every change, tick, and note matches on both instances.\tRig (#12837) and Japan world (#12975) merged; unified Story 1 scorer & Rung 3/4 runner in cfs#13016.\n" +
    "s2-01\ts2\t1\tpassing-live\tcfs#12592,cfs#12681,cfs#12647\tAsk\tAna's one sentence builds Milo's school tracker from mail and calendar with an open-ended standing want.\tRun 3 (12/16): tracker page, checklist, home loom, and 3/3 Step 1b spam checks PASSED.\n" +
    "s2-02\ts2\t2\tmerged\tcfs#12512,cfs#12794,cfs#12973\tShare with two\tSam and Jorge each open the tracker and gain their own standing want.\tProduct code merged on main; 3-instance harness for Steps 2, 4, 9-12 in cfs#12973.\n" +
    "s2-03\ts2\t3\tmerged\tcfs#12647,cfs#12790\tA newsletter\tSchool's bulk weekly newsletter adds the science fair and its form due date.\tRun 3 (12/16): 2/3 PASSED (form due date + woken tracker job added item).\n" +
    "s2-04\ts2\t4\tmerged\tcfs#12794,cfs#12852,cfs#12973\tMail to one parent\tTeacher emails Sam alone that reading log is due Thursday; Sam's agent adds it for all three.\tDepends on R3/G1 x SHARED_ARTIFACT alignment; multi-instance harness in cfs#12973.\n" +
    "s2-05\ts2\t5\tmerged\tcfs#12790,cfs#12791\tSomeone takes a task\tJorge texts group 'I'll sign the fair form'; item shows Jorge has it.\tRun 3 (12/16): diagnosing item owner text & changelog row.\n" +
    "s2-06\ts2\t6\tpassing-live\tcfs#12790,cfs#12791\tSomeone does it\tJorge texts 'signed and sent'; item is ticked naming his text.\tRun 3 (12/16): PASSED live — woke tracker, ticked form item naming Jorge, and wrote changelog row.\n" +
    "s2-07\ts2\t7\tmerged\tcfs#12681\tA deadline with nobody on it\tFair fee due Friday with no owner; Wednesday timer nudges each parent with a suggestion.\tRun 3 (12/16): wake continuation timing under investigation.\n" +
    "s2-08\ts2\t8\tmerged\tcfs#12663,cfs#12795\tA change that contradicts\tLater mail moves fair from 12th to 19th; tracker updates once, changelog records why, calendar change offered.\tRun 3 (12/16): calendar-unchanged check PASSED.\n" +
    "s2-09\ts2\t9\topen-pr\tcfs#12460,cfs#12973\tReassign by chatting\tAna tells Weaver 'Sam should take the bake sale instead of me'; item changes hands.\tMulti-instance harness for Steps 2, 4, 9-12 in cfs#12973.\n" +
    "s2-10\ts2\t10\topen-pr\tcfs#12837,cfs#12973\tThree agents, one text\tSam texts group that pickup moves to 3:30 Fridays; tracker changes once across three instances.\tRig merged (#12837); 3-instance Story 2 harness in cfs#12973.\n" +
    "s2-11\ts2\t11\topen-pr\tcfs#12836,cfs#12972\tPrepare, then confirm\tTrip form reply prepared as button; leaves only when pressing parent confirms; press logged in changelog.\tSlice A (ARTIFACT_PRESS) in cfs#12836; Slice B prompt in cfs#12972.\n" +
    "s2-12\ts2\t12\topen-pr\tcfs#12973\tWeeks later\tAfter weeks of mail the tracker stays accurate, done items clear out, and upkeep cost is measured.\tHarness included in cfs#12973.\n" +
    "s3-01\ts3\t1\tmerged\tcfs#12677,cfs#12685,cfs#12793\tAsk\tPriya's one sentence builds the Lighthouse tracker listing open PRs she is involved in and planned items.\tVerified across Story 3 live runs.\n" +
    "s3-02\ts3\t2\tmerged\tcfs#12794,cfs#12970\tShare with the team\tTomas and Wen each open the tracker and gain their own standing want.\tParticipant mode harness (--as tomas|wen) merged in cfs#12970.\n" +
    "s3-03\ts3\t3\tpassing-live\tcfs#12454,cfs#12685\tA pull request merges\tTomas's sign-in PR merges; item is ticked once naming the PR.\tPASSED live — PR #2 merge woke tracker, ticked once naming PR #2, matched repo truth.\n" +
    "s3-04\ts3\t4\tmerged\tcfs#12970,cfs#12852\tWork nobody listed\tWen opens a PR not yet on the tracker; her agent adds it in progress with her name.\tcfs#12970 merged; watch cfs#12852 R3/G1.\n" +
    "s3-05\ts3\t5\tmerged\tcfs#12454,cfs#12677\tA review asks for changes\tReview on Wen's PR asks for changes; item notes it once despite both Wen and reviewer receiving it.\tMerged; verify on row-runtime port.\n" +
    "s3-06\ts3\t6\tmerged\tcfs#12837,cfs#12970\tSaid in the loom's chat\tPriya writes 'I'll take the release notes' in loom chat; item shows Priya has it.\tFabriChat helper (#12837) and participant mode (#12970) merged.\n" +
    "s3-07\ts3\t7\topen-pr\tcfs#12460,labs#10586,cfs#13018\tChanged by asking\tTomas tells Weaver 'move offline mode to the next milestone'; item moves to later section.\tRunner chat harness fix in cfs#13018.\n" +
    "s3-08\ts3\t8\tpassing-live\tcfs#12591,cfs#12792,cfs#12511\tTwo merges in a minute\tTwo PRs merge within a minute; both ticks land with no lost write and no correction-limit block.\tPASSED live — PRs #1 and #3 merged 45s apart, both ticked cleanly with zero lost writes.\n" +
    "s3-09\ts3\t9\tnot-started\tcfs#12677\tA busy day\tTens of PR events arrive across the team; tracker stays right and job count + cost per instance are recorded.\tBusy-day slice pending after core steps pass cleanly.\n" +
    "s3-10\ts3\t10\tpassing-live\tcfs#12677\tAgainst the truth\tDeterministic comparator confirms every merged PR's item is ticked once and no stray ticks exist.\tPASSED live — deterministic truth.py check agreed with repo.\n" +
    "s3-11\ts3\t11\tmerged\tcfs#12663,cfs#12795\tThe history\tChangelog reads as milestone history: what merged, who took what, what moved out.\tChangelog landed; verify end-to-end on row-runtime."
  );
}

export function seedScorecardsTsv(): string {
  return (
    "run-m0-6b\tm0\tM0 Run 6b\t2026-12-16\tab78037ee8\t20\t2\t0\t0\t47.3\t5.73\t1797444000000\t0 M1 regressions; lois-3 passed 3/3; checklist IDs survived 6 rewrites.\n" +
    "run-s1-contract-1215\ts1\tRung 2 Real-Toolshed Contract + Probes 2-5\t2026-12-15\t92cae254dd\t35\t0\t0\t7\t2.3\t0\t1797372000000\tReal-toolshed contract 35/35 + Probes 2-5 sharing audit 4/4 PASSED.\n" +
    "run-s2-3\ts2\tStory 2 Run 3 (steps 1-8)\t2026-12-16\t265a3f4b8d\t9\t9\t0\t3\t70.1\t13.21\t1797462480000\tStep 1b spam 3/3, Step 3 newsletter woken job, Step 6 Jorge tick + changelog, and Step 8 calendar unchanged PASSED.\n" +
    "run-s3-4c\ts3\tStory 3 Run 4c (--busy-count 0)\t2026-12-16\tab78037ee8\t4\t8\t1\t7\t104\t0\t1797457860000\tSteps 3, 7-truth, 8 (two merges 45s apart), and 10 PASSED."
  );
}

export function seedTopicsTsv(): string {
  return (
    "4271\t1797379200000\tArtifacts M1 Hub\tPrimary milestone hub: progress, design questions, and links to sub-topics.\n" +
    "4554\t1797379200000\tM1 x Intentions Coordination Ledger\tShared file-overlap & instruction-budget ledger with Tony's team and Berni's wants unification.\n" +
    "4480\t1797379200000\tLabs Surface for Rust Runtime\tCLI protocol + runtime surface M1 relies on across Berni's Rust cutover.\n" +
    "4616\t1797444000000\tTony's Team Handoff\tOvernight non-prompt PR merge order, safety-layer reviews, and eval results."
  );
}

export function seedQuestionsTsv(): string {
  return (
    "tq-r3-shared-artifact\t4554\t1797379200000\tR3/G1 (cfs#12852) x SHARED_ARTIFACT (cfs#12794): should R3 cover host-created participant standing wants directly, or rely on confirmed R1b stance?\tRaised in top/4554 Comment 24; affects S1 Step 8, S2 Step 4, S3 Step 4.\n" +
    "tq-oa2b-keeper\t4554\t1797379200000\tUpcoming OA2b (brief.py/brief_host.py): ensure #12790's standing-keeper route=None exemption survives until OA2c.\tFlagged in top/4554 Comment 24.\n" +
    "tq-watershed-cutover\t4271\t1797455000000\tWatershed cutover: wire cf-github-store + Topics InstanceRef into Weaver's pattern.run flow for M2 in-app tracker authoring.\tFollow-on after Compiled Row Runtime v2 (#10529) and CFS cf-github-store."
  );
}

export function seedDecisionsTsv(): string {
  return (
    "dec-r3-shared-artifact\toverlap\tR3/G1 x SHARED_ARTIFACT: cover host participant wants or require R1b?\tcfs#12852 introduces release-by-stance (R3) + guards (G1). Participant standing wants from cfs#12794 are created by='host' with instructs=False.\tAlign with Berni in top/4554 to treat SHARED_ARTIFACT participant wants as covering updates to their bound piece.\ttop/4554 · cfs#12852 · cfs#12794\n" +
    "dec-s2-dup-card\ts2\tStory 2 duplicate 'Milo's science fair' card beside kept tracker\tNewsletter brief created a second card because brief rules count cards rather than kept artifacts.\tDecide whether to fix in brief prompt lines or card-admission check (coordinate with Tony's brief PRs).\tstory-2/OWN-TEXTS-AND-SECOND-CARD-2026-12-15.md\n" +
    "dec-s3-rung3-key\ts3\tStory 3 Rung 3 key ruling (E1): accept machine key or wait for own-key?\tThrowaway participant instances currently sign with the machine key unless own-key lands first.\tAccept machine key for Rung 3 rehearsal while tracking own-key separately.\tcfs#12970 · story-3/FOR-GIDEON.md\n" +
    "dec-tm-numbering\toverlap\tAssign threat-model (TM) row numbers at merge time instead of on branches\tParallel M1 branches repeatedly collide on TM-NNN row numbers during review.\tSwitch to placeholder IDs on branches and assign sequential TM numbers on merge.\tshared/FILE-CLAIMS.md"
  );
}
