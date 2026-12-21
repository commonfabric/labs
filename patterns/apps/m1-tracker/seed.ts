/**
 * Inline canonical seed data for the Artifacts M1 Project Tracker (v2).
 *
 * Compiled Row Runtime v2 bundles `.ts`/`.tsx` imports only (no `dataFile()`),
 * so the canonical M1 catalog lives directly as a typed constant here.
 */

import type {
  DecisionValue,
  MilestoneStep,
  PullRequestReadiness,
  RunScorecardValue,
  TopicQuestionValue,
  TrackedTopicValue,
  WatchedPrValue,
} from "./types.ts";

export function seedSteps(): MilestoneStep[] {
  return [
    {
      id: "m0-baseline",
      track: "m0",
      stepNumber: 1,
      title: "M0 22-check Japan trip baseline",
      description:
        "Single-instance end-to-end Japan trip artifact: ask, change by asking, Lois/ryokan/airline arrivals, reopen, checklist ID survival.",
      status: "passing-live",
      linkedPrs: ["cfs#12514", "cfs#12816", "cfs#13002"],
      note:
        "Run 6b (12/16): 20/22 passed, 0 M1 regressions, lois-3 passed 3/3; scorer fixes landed in cfs#13002.",
      updatedAt: 0,
    },
    {
      id: "s1-01",
      track: "s1",
      stepNumber: 1,
      title: "Ask, and open it",
      description:
        "One sentence in the pill ends with a plan built on the calendar hold, which opens from the answer.",
      status: "passing-live",
      linkedPrs: [],
      note: "Proven in M0 live runs.",
      updatedAt: 0,
    },
    {
      id: "s1-02",
      track: "s1",
      stepNumber: 2,
      title: "Change it by asking",
      description:
        "A change asked in the pill with the plan open lands in that plan and says where it came from.",
      status: "passing-live",
      linkedPrs: [],
      note: "Proven in M0 live runs.",
      updatedAt: 0,
    },
    {
      id: "s1-03",
      track: "s1",
      stepNumber: 3,
      title: "Messages change it",
      description:
        "Lois's texts, ryokan mail, and airline mail each change the plan unasked, naming their source.",
      status: "passing-live",
      linkedPrs: ["cfs#12816"],
      note: "Proven in M0 Run 4 (22/22) and Run 6b (lois-3 3/3).",
      updatedAt: 0,
    },
    {
      id: "s1-04",
      track: "s1",
      stepNumber: 4,
      title: "Find it again",
      description:
        "The plan is among Clark's looms with every change still in it.",
      status: "passing-live",
      linkedPrs: [],
      note: "Proven in M0; desktop manual reopen tracked alongside Step 15.",
      updatedAt: 0,
    },
    {
      id: "s1-05",
      track: "s1",
      stepNumber: 5,
      title: "Change it by chatting",
      description:
        "In the plan's loom Clark tells Weaver 'move Nara to the 16th'; the plan changes and chat confirms.",
      status: "merged",
      linkedPrs: ["cfs#12460", "labs#10586", "cfs#12945"],
      note: "Loom chat door merged; verify live in 2-instance Story 1 run.",
      updatedAt: 0,
    },
    {
      id: "s1-06",
      track: "s1",
      stepNumber: 6,
      title: "Share it",
      description:
        "Clark shares the loom with Lois; sharing screen warns of private data; Lois sees the page and her ticks/notes sync.",
      status: "merged",
      linkedPrs: ["cfs#12664", "cfs#12648", "cfs#12665", "labs#10596"],
      note:
        "Piece-is-truth write path, tick/note preservation, and labs#10596 merged; 2-instance runner in cfs#13016.",
      updatedAt: 0,
    },
    {
      id: "s1-07",
      track: "s1",
      stepNumber: 7,
      title: "Lois's side takes it up",
      description:
        "When Lois opens the plan, her service gains a standing want for it, which she can see and remove.",
      status: "merged",
      linkedPrs: ["cfs#12512", "cfs#12794", "cfs#12977"],
      note:
        "Host-filed standing want, participant binding, and S8 first-deploy gating merged; needs 2-instance live run.",
      updatedAt: 0,
    },
    {
      id: "s1-08",
      track: "s1",
      stepNumber: 8,
      title: "News only Lois received",
      description:
        "Tea house confirms ceremony to Lois alone; her agent reads the live piece, writes under pinned hash, and Clark sees it.",
      status: "merged",
      linkedPrs: ["cfs#12794", "cfs#12837", "cfs#12977", "cfs#12852"],
      note:
        "Rig (#12837) and S8 write-time toldLooms (#12977) merged; watch R3/G1 x SHARED_ARTIFACT overlap on cfs#12852.",
      updatedAt: 0,
    },
    {
      id: "s1-09",
      track: "s1",
      stepNumber: 9,
      title: "One message, two agents",
      description:
        "A mail to both moves ryokan check-in; second agent's pinned write gives up, rereads, sees change, stops.",
      status: "merged",
      linkedPrs: ["cfs#12511", "cfs#12817", "cfs#12837"],
      note:
        "Pinned setsrc, real-toolshed contract (35/35), and 2-instance rig (#12837) merged; awaiting Rung 4 run.",
      updatedAt: 0,
    },
    {
      id: "s1-10",
      track: "s1",
      stepNumber: 10,
      title: "Two changes at once",
      description:
        "Lois asks Weaver for dinner on the 17th while Clark's agent writes airline news; retry lands both.",
      status: "merged",
      linkedPrs: ["cfs#12449", "cfs#12664", "labs#10573"],
      note: "Table-top & pinned retry merged; needs 2-instance live run.",
      updatedAt: 0,
    },
    {
      id: "s1-11",
      track: "s1",
      stepNumber: 11,
      title: "Something private lands",
      description:
        "Airline mail to Clark alone lands on the shared plan under default sharing want without holding back.",
      status: "open-pr",
      linkedPrs: ["cfs#12852"],
      note:
        "Release-by-stance R3/G1 in cfs#12852; open overlap question with SHARED_ARTIFACT.",
      updatedAt: 0,
    },
    {
      id: "s1-12",
      track: "s1",
      stepNumber: 12,
      title: "A guard holds",
      description:
        "Clark's guard keeps Lois's birthday dinner off the shared plan; confirmation arrives only as Clark's suggestion.",
      status: "open-pr",
      linkedPrs: ["cfs#12852"],
      note: "G1 guard enforcement in cfs#12852.",
      updatedAt: 0,
    },
    {
      id: "s1-13",
      track: "s1",
      stepNumber: 13,
      title: "A message in the loom's chat",
      description:
        "Lois writes in the loom's FabriChat that she booked the 10:00 slot; the plan updates.",
      status: "merged",
      linkedPrs: ["cfs#12837", "cfs#13016"],
      note:
        "Probe 5 FabriChat helper merged in cfs#12837; wired into Story 1 runner.",
      updatedAt: 0,
    },
    {
      id: "s1-14",
      track: "s1",
      stepNumber: 14,
      title: "What changed",
      description:
        "Changelog lists every change in order with actor and prompt, without quoting private mail.",
      status: "merged",
      linkedPrs: ["cfs#12663", "cfs#12795"],
      note:
        "Changelog shell and service half merged; needs 2-instance live verification.",
      updatedAt: 0,
    },
    {
      id: "s1-15",
      track: "s1",
      stepNumber: 15,
      title: "Find it again, both sides",
      description:
        "Both leave and reopen the plan; every change, tick, and note matches on both instances.",
      status: "open-pr",
      linkedPrs: ["cfs#12837", "cfs#12975", "cfs#13016"],
      note:
        "Rig (#12837) and Japan world (#12975) merged; unified Story 1 scorer & Rung 3/4 runner in cfs#13016.",
      updatedAt: 0,
    },
    {
      id: "s2-01",
      track: "s2",
      stepNumber: 1,
      title: "Ask",
      description:
        "Ana's one sentence builds Milo's school tracker from mail and calendar with an open-ended standing want.",
      status: "passing-live",
      linkedPrs: ["cfs#12592", "cfs#12681", "cfs#12647"],
      note:
        "Run 3 (12/16): tracker page, checklist, home loom, and 3/3 Step 1b spam checks PASSED.",
      updatedAt: 0,
    },
    {
      id: "s2-02",
      track: "s2",
      stepNumber: 2,
      title: "Share with two",
      description:
        "Sam and Jorge each open the tracker and gain their own standing want.",
      status: "merged",
      linkedPrs: ["cfs#12512", "cfs#12794", "cfs#12973"],
      note:
        "Product code merged on main; 3-instance harness for Steps 2, 4, 9-12 in cfs#12973.",
      updatedAt: 0,
    },
    {
      id: "s2-03",
      track: "s2",
      stepNumber: 3,
      title: "A newsletter",
      description:
        "School's bulk weekly newsletter adds the science fair and its form due date.",
      status: "merged",
      linkedPrs: ["cfs#12647", "cfs#12790"],
      note:
        "Run 3 (12/16): 2/3 PASSED (form due date + woken tracker job added item).",
      updatedAt: 0,
    },
    {
      id: "s2-04",
      track: "s2",
      stepNumber: 4,
      title: "Mail to one parent",
      description:
        "Teacher emails Sam alone that reading log is due Thursday; Sam's agent adds it for all three.",
      status: "merged",
      linkedPrs: ["cfs#12794", "cfs#12852", "cfs#12973"],
      note:
        "Depends on R3/G1 x SHARED_ARTIFACT alignment; multi-instance harness in cfs#12973.",
      updatedAt: 0,
    },
    {
      id: "s2-05",
      track: "s2",
      stepNumber: 5,
      title: "Someone takes a task",
      description:
        "Jorge texts group 'I'll sign the fair form'; item shows Jorge has it.",
      status: "merged",
      linkedPrs: ["cfs#12790", "cfs#12791"],
      note: "Run 3 (12/16): diagnosing item owner text & changelog row.",
      updatedAt: 0,
    },
    {
      id: "s2-06",
      track: "s2",
      stepNumber: 6,
      title: "Someone does it",
      description:
        "Jorge texts 'signed and sent'; item is ticked naming his text.",
      status: "passing-live",
      linkedPrs: ["cfs#12790", "cfs#12791"],
      note:
        "Run 3 (12/16): PASSED live — woke tracker, ticked form item naming Jorge, and wrote changelog row.",
      updatedAt: 0,
    },
    {
      id: "s2-07",
      track: "s2",
      stepNumber: 7,
      title: "A deadline with nobody on it",
      description:
        "Fair fee due Friday with no owner; Wednesday timer nudges each parent with a suggestion.",
      status: "merged",
      linkedPrs: ["cfs#12681"],
      note: "Run 3 (12/16): wake continuation timing under investigation.",
      updatedAt: 0,
    },
    {
      id: "s2-08",
      track: "s2",
      stepNumber: 8,
      title: "A change that contradicts",
      description:
        "Later mail moves fair from 12th to 19th; tracker updates once, changelog records why, calendar change offered.",
      status: "merged",
      linkedPrs: ["cfs#12663", "cfs#12795"],
      note: "Run 3 (12/16): calendar-unchanged check PASSED.",
      updatedAt: 0,
    },
    {
      id: "s2-09",
      track: "s2",
      stepNumber: 9,
      title: "Reassign by chatting",
      description:
        "Ana tells Weaver 'Sam should take the bake sale instead of me'; item changes hands.",
      status: "open-pr",
      linkedPrs: ["cfs#12460", "cfs#12973"],
      note: "Multi-instance harness for Steps 2, 4, 9-12 in cfs#12973.",
      updatedAt: 0,
    },
    {
      id: "s2-10",
      track: "s2",
      stepNumber: 10,
      title: "Three agents, one text",
      description:
        "Sam texts group that pickup moves to 3:30 Fridays; tracker changes once across three instances.",
      status: "open-pr",
      linkedPrs: ["cfs#12837", "cfs#12973"],
      note: "Rig merged (#12837); 3-instance Story 2 harness in cfs#12973.",
      updatedAt: 0,
    },
    {
      id: "s2-11",
      track: "s2",
      stepNumber: 11,
      title: "Prepare, then confirm",
      description:
        "Trip form reply prepared as button; leaves only when pressing parent confirms; press logged in changelog.",
      status: "open-pr",
      linkedPrs: ["cfs#12836", "cfs#12972"],
      note:
        "Slice A (ARTIFACT_PRESS) in cfs#12836; Slice B prompt in cfs#12972.",
      updatedAt: 0,
    },
    {
      id: "s2-12",
      track: "s2",
      stepNumber: 12,
      title: "Weeks later",
      description:
        "After weeks of mail the tracker stays accurate, done items clear out, and upkeep cost is measured.",
      status: "open-pr",
      linkedPrs: ["cfs#12973"],
      note: "Harness included in cfs#12973.",
      updatedAt: 0,
    },
    {
      id: "s3-01",
      track: "s3",
      stepNumber: 1,
      title: "Ask",
      description:
        "Priya's one sentence builds the Lighthouse tracker listing open PRs she is involved in and planned items.",
      status: "merged",
      linkedPrs: ["cfs#12677", "cfs#12685", "cfs#12793"],
      note: "Verified across Story 3 live runs.",
      updatedAt: 0,
    },
    {
      id: "s3-02",
      track: "s3",
      stepNumber: 2,
      title: "Share with the team",
      description:
        "Tomas and Wen each open the tracker and gain their own standing want.",
      status: "merged",
      linkedPrs: ["cfs#12794", "cfs#12970"],
      note: "Participant mode harness (--as tomas|wen) merged in cfs#12970.",
      updatedAt: 0,
    },
    {
      id: "s3-03",
      track: "s3",
      stepNumber: 3,
      title: "A pull request merges",
      description:
        "Tomas's sign-in PR merges; item is ticked once naming the PR.",
      status: "passing-live",
      linkedPrs: ["cfs#12454", "cfs#12685"],
      note:
        "PASSED live — PR #2 merge woke tracker, ticked once naming PR #2, matched repo truth.",
      updatedAt: 0,
    },
    {
      id: "s3-04",
      track: "s3",
      stepNumber: 4,
      title: "Work nobody listed",
      description:
        "Wen opens a PR not yet on the tracker; her agent adds it in progress with her name.",
      status: "merged",
      linkedPrs: ["cfs#12970", "cfs#12852"],
      note: "cfs#12970 merged; watch cfs#12852 R3/G1.",
      updatedAt: 0,
    },
    {
      id: "s3-05",
      track: "s3",
      stepNumber: 5,
      title: "A review asks for changes",
      description:
        "Review on Wen's PR asks for changes; item notes it once despite both Wen and reviewer receiving it.",
      status: "merged",
      linkedPrs: ["cfs#12454", "cfs#12677"],
      note: "Merged; verify on row-runtime port.",
      updatedAt: 0,
    },
    {
      id: "s3-06",
      track: "s3",
      stepNumber: 6,
      title: "Said in the loom's chat",
      description:
        "Priya writes 'I'll take the release notes' in loom chat; item shows Priya has it.",
      status: "merged",
      linkedPrs: ["cfs#12837", "cfs#12970"],
      note: "FabriChat helper (#12837) and participant mode (#12970) merged.",
      updatedAt: 0,
    },
    {
      id: "s3-07",
      track: "s3",
      stepNumber: 7,
      title: "Changed by asking",
      description:
        "Tomas tells Weaver 'move offline mode to the next milestone'; item moves to later section.",
      status: "open-pr",
      linkedPrs: ["cfs#12460", "labs#10586", "cfs#13018"],
      note: "Runner chat harness fix in cfs#13018.",
      updatedAt: 0,
    },
    {
      id: "s3-08",
      track: "s3",
      stepNumber: 8,
      title: "Two merges in a minute",
      description:
        "Two PRs merge within a minute; both ticks land with no lost write and no correction-limit block.",
      status: "passing-live",
      linkedPrs: ["cfs#12591", "cfs#12792", "cfs#12511"],
      note:
        "PASSED live — PRs #1 and #3 merged 45s apart, both ticked cleanly with zero lost writes.",
      updatedAt: 0,
    },
    {
      id: "s3-09",
      track: "s3",
      stepNumber: 9,
      title: "A busy day",
      description:
        "Tens of PR events arrive across the team; tracker stays right and job count + cost per instance are recorded.",
      status: "not-started",
      linkedPrs: ["cfs#12677"],
      note: "Busy-day slice pending after core steps pass cleanly.",
      updatedAt: 0,
    },
    {
      id: "s3-10",
      track: "s3",
      stepNumber: 10,
      title: "Against the truth",
      description:
        "Deterministic comparator confirms every merged PR's item is ticked once and no stray ticks exist.",
      status: "passing-live",
      linkedPrs: ["cfs#12677"],
      note: "PASSED live — deterministic truth.py check agreed with repo.",
      updatedAt: 0,
    },
    {
      id: "s3-11",
      track: "s3",
      stepNumber: 11,
      title: "The history",
      description:
        "Changelog reads as milestone history: what merged, who took what, what moved out.",
      status: "merged",
      linkedPrs: ["cfs#12663", "cfs#12795"],
      note: "Changelog landed; verify end-to-end on row-runtime.",
      updatedAt: 0,
    },
  ];
}

export function seedRunScorecards(): RunScorecardValue[] {
  return [
    {
      id: "run-m0-6b",
      track: "m0",
      runLabel: "M0 Run 6b",
      date: "2026-12-16",
      commit: "ab78037ee8",
      passed: 20,
      failed: 2,
      notReached: 0,
      notJudged: 0,
      durationMin: 47.3,
      costUsd: 5.73,
      summary:
        "0 M1 regressions; lois-3 passed 3/3; checklist IDs survived 6 rewrites.",
      updatedAt: 1797444000000,
    },
    {
      id: "run-s1-contract-1215",
      track: "s1",
      runLabel: "Rung 2 Real-Toolshed Contract + Probes 2-5",
      date: "2026-12-15",
      commit: "92cae254dd",
      passed: 35,
      failed: 0,
      notReached: 0,
      notJudged: 7,
      durationMin: 2.3,
      costUsd: 0,
      summary:
        "Real-toolshed contract 35/35 + Probes 2-5 sharing audit 4/4 PASSED.",
      updatedAt: 1797372000000,
    },
    {
      id: "run-s2-3",
      track: "s2",
      runLabel: "Story 2 Run 3 (steps 1-8)",
      date: "2026-12-16",
      commit: "265a3f4b8d",
      passed: 9,
      failed: 9,
      notReached: 0,
      notJudged: 3,
      durationMin: 70.1,
      costUsd: 13.21,
      summary:
        "Step 1b spam 3/3, Step 3 newsletter woken job, Step 6 Jorge tick + changelog, and Step 8 calendar unchanged PASSED.",
      updatedAt: 1797462480000,
    },
    {
      id: "run-s3-4c",
      track: "s3",
      runLabel: "Story 3 Run 4c (--busy-count 0)",
      date: "2026-12-16",
      commit: "ab78037ee8",
      passed: 4,
      failed: 8,
      notReached: 1,
      notJudged: 7,
      durationMin: 104.0,
      costUsd: 0,
      summary: "Steps 3, 7-truth, 8 (two merges 45s apart), and 10 PASSED.",
      updatedAt: 1797457860000,
    },
  ];
}

export function seedWatchedPrs(): WatchedPrValue[] {
  return [
    {
      key: "commonfabric/cfs#12852",
      repo: "commonfabric/cfs",
      number: 12852,
      track: "overlap",
      reason:
        "Berni's release-by-stance R3 + G1 (+844 chars to STANDING_RESERVE); directly interacts with wp-4 SHARED_ARTIFACT.",
      addedAt: 1797379200000,
    },
  ];
}

export function seedTrackedTopics(): TrackedTopicValue[] {
  return [
    {
      number: 4271,
      label: "Artifacts M1 Hub",
      role:
        "Primary milestone hub: progress, design questions, and links to sub-topics.",
      addedAt: 1797379200000,
    },
    {
      number: 4554,
      label: "M1 x Intentions Coordination Ledger",
      role:
        "Shared file-overlap & instruction-budget ledger with Tony's team and Berni's wants unification.",
      addedAt: 1797379200000,
    },
    {
      number: 4480,
      label: "Labs Surface for Rust Runtime",
      role:
        "CLI protocol + runtime surface M1 relies on across Berni's Rust cutover.",
      addedAt: 1797379200000,
    },
    {
      number: 4616,
      label: "Tony's Team Handoff",
      role:
        "Overnight non-prompt PR merge order, safety-layer reviews, and eval results.",
      addedAt: 1797444000000,
    },
  ];
}

export function seedTopicQuestions(): TopicQuestionValue[] {
  return [
    {
      id: "tq-r3-shared-artifact",
      topicNumber: 4554,
      question:
        "R3/G1 (cfs#12852) x SHARED_ARTIFACT (cfs#12794): should R3 cover host-created participant standing wants directly, or rely on confirmed R1b stance?",
      status: "open",
      note:
        "Raised in top/4554 Comment 24; affects S1 Step 8, S2 Step 4, S3 Step 4.",
      createdAt: 1797379200000,
      updatedAt: 1797379200000,
    },
    {
      id: "tq-oa2b-keeper",
      topicNumber: 4554,
      question:
        "Upcoming OA2b (brief.py/brief_host.py): ensure #12790's standing-keeper route=None exemption survives until OA2c.",
      status: "open",
      note: "Flagged in top/4554 Comment 24.",
      createdAt: 1797379200000,
      updatedAt: 1797379200000,
    },
    {
      id: "tq-watershed-cutover",
      topicNumber: 4271,
      question:
        "Watershed cutover: wire cf-github-store + Topics InstanceRef into Weaver's pattern.run flow for M2 in-app tracker authoring.",
      status: "open",
      note:
        "Follow-on after Compiled Row Runtime v2 (#10529) and CFS cf-github-store.",
      createdAt: 1797455000000,
      updatedAt: 1797455000000,
    },
  ];
}

export function seedDecisions(): DecisionValue[] {
  return [
    {
      id: "dec-r3-shared-artifact",
      title:
        "R3/G1 x SHARED_ARTIFACT: cover host participant wants or require R1b?",
      track: "overlap",
      context:
        "cfs#12852 introduces release-by-stance (R3) + guards (G1). Participant standing wants from cfs#12794 are created by='host' with instructs=False.",
      recommendation:
        "Align with Berni in top/4554 to treat SHARED_ARTIFACT participant wants as covering updates to their bound piece.",
      status: "open",
      decisionNote: "",
      relatedRef: "top/4554 · cfs#12852 · cfs#12794",
      createdAt: 1797379200000,
      updatedAt: 1797379200000,
    },
    {
      id: "dec-s2-dup-card",
      title: "Story 2 duplicate 'Milo's science fair' card beside kept tracker",
      track: "s2",
      context:
        "Newsletter brief created a second card because brief rules count cards rather than kept artifacts.",
      recommendation:
        "Decide whether to fix in brief prompt lines or card-admission check (coordinate with Tony's brief PRs).",
      status: "open",
      decisionNote: "",
      relatedRef: "story-2/OWN-TEXTS-AND-SECOND-CARD-2026-12-15.md",
      createdAt: 1797379200000,
      updatedAt: 1797379200000,
    },
    {
      id: "dec-s3-rung3-key",
      title:
        "Story 3 Rung 3 key ruling (E1): accept machine key or wait for own-key?",
      track: "s3",
      context:
        "Throwaway participant instances currently sign with the machine key unless own-key lands first.",
      recommendation:
        "Accept machine key for Rung 3 rehearsal while tracking own-key separately.",
      status: "open",
      decisionNote: "",
      relatedRef: "cfs#12970 · story-3/FOR-GIDEON.md",
      createdAt: 1797379200000,
      updatedAt: 1797379200000,
    },
    {
      id: "dec-tm-numbering",
      title:
        "Assign threat-model (TM) row numbers at merge time instead of on branches",
      track: "overlap",
      context:
        "Parallel M1 branches repeatedly collide on TM-NNN row numbers during review.",
      recommendation:
        "Switch to placeholder IDs on branches and assign sequential TM numbers on merge.",
      status: "open",
      decisionNote: "",
      relatedRef: "shared/FILE-CLAIMS.md",
      createdAt: 1797379200000,
      updatedAt: 1797379200000,
    },
  ];
}

export function seedInitialPullRequests(): PullRequestReadiness[] {
  return [
    {
      key: "commonfabric/cfs#12852",
      repo: "commonfabric/cfs",
      number: 12852,
      title: "Wants unification: release-by-stance (R3) and guards (G1)",
      url: "https://github.com/commonfabric/cfs/pull/12852",
      author: "seefeldb",
      headRefName: "berni/release-by-stance-r3-g1",
      baseRefName: "main",
      state: "open",
      isDraft: false,
      createdAt: "2026-12-15T16:00:00Z",
      updatedAt: "2026-12-16T18:00:00Z",
      mergedAt: "",
      track: "overlap",
      mergeable: "UNKNOWN",
      reviewDecision: "",
      checks: {
        rollup: "pending",
        total: 0,
        failed: [],
        pendingCount: 0,
      },
      cubic: { signedOff: false, unresolvedThreads: 0, lastReviewAt: "" },
      astra: {
        verdict: "none",
        summary:
          "Bind cf-github-store or run tasks/m1-tracker/sync-m1.ts for live CI, Astra verdict, and Cubic threads.",
        updatedAt: "",
        url: "",
      },
      source: "seed",
    },
  ];
}
