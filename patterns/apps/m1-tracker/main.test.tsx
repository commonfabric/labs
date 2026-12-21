/** Native Compiled Row Runtime v2 tests for the Artifacts M1 Project Tracker. */

import { button, test } from "@commonfabric/pattern-language/test";
import { Topics } from "../topics/ui.tsx";
import { GithubStoreFixture } from "./github-store.fixture.ts";
import { M1Tracker } from "./main.tsx";

export const milestoneAndReaderAccess = test(
  "tracks milestone steps, scorecards, and reader-safe tab navigation",
  (t) => {
    const owner = t.owner("Gideon");
    const reader = t.reader("Teammate");
    const app = M1Tracker({});
    return [
      owner.sees(app.activeView, "matrix"),
      owner.sees(app.seeded, false),
      owner.sends(app.seedM1Defaults, undefined),
      owner.sees(app.seeded, true),
      owner.sees(app.openDecisionCount, 4),
      owner.sees(app.topicsLive, false),
      owner.sees(app.githubStoreLive, false),
      // Readers can switch tabs freely via AdmitsSender, but cannot mutate durable state.
      reader.presses(button("PR Pipeline", app)),
      reader.sees(app.activeView, "prs"),
      reader.presses(button("Topics Pulse", app)),
      reader.sees(app.activeView, "topics"),
      reader.sends(app.setStepStatus, {
        stepId: "s1-08",
        status: "passing-live",
      }).refused("policy"),
      // Owner updates a milestone step and records a live-run scorecard.
      owner.sends(app.setStepStatus, {
        stepId: "s1-08",
        status: "passing-live",
        note: "Verified on Watershed 2-instance run.",
      }),
      owner.sends(app.publishRunScorecard, {
        track: "s1",
        runLabel: "Watershed Run 1",
        date: "2026-12-20",
        commit: "4a050b9ca9",
        passed: 15,
        failed: 0,
        summary: "All 15 Story 1 steps passed on row runtime.",
      }),
      owner.sees(app.activity, [
        { body: "Loaded canonical M1 milestone catalog" },
        { body: "Updated milestone step s1-08 to passing-live" },
        { body: "Recorded S1 scorecard: Watershed Run 1 (15 pass / 0 fail)" },
      ]),
    ];
  },
);

export const liveTopicsBoardComposition = test(
  "reactively rolls up tracked topics from Watershed's Topics board",
  (t) => {
    const owner = t.owner("Gideon");
    const board = Topics({});
    const app = M1Tracker({ topicsBoard: board });
    return [
      owner.sends(app.seedM1Defaults, undefined),
      owner.sends(board.file, {
        rows: [
          {
            author: "Gideon",
            title: "Artifacts M1 Watershed Hub",
            body: "Coordinating the Compiled Row Runtime v2 cutover.",
            continuation: [],
          },
          {
            author: "Berni",
            title: "Runtime v2 Rollout",
            body: "Single board Topics migration complete.",
            continuation: [],
          },
        ],
      }),
      owner.sends(app.addTopic, {
        number: 1,
        label: "Watershed Hub",
        role: "Live topic #1",
      }),
      // Live cross-space InstanceRef tracks Watershed Topics board revision.
      owner.sees(app.topicsLive, true),
      owner.sees(app.topicsBoardRevision, 1),
      // Syncing thread rollups populates titles/authors/snippets for tracked topics.
      owner.sends(app.publishTopicsSnapshot, {
        revision: 1,
        topics: [
          {
            number: 1,
            title: "Artifacts M1 Watershed Hub",
            author: "Gideon",
            commentCount: 2,
            lastActivityMs: 1_766_200_000_000,
            bodySnippet: "Coordinating the Compiled Row Runtime v2 cutover.",
          },
        ],
      }),
      owner.sees(app.topicsSnapshotRevision, 1),
      owner.sees(app.topicRollups, [
        { number: 4271, liveConnected: false },
        { number: 4554, liveConnected: false },
        { number: 4480, liveConnected: false },
        { number: 4616, liveConnected: false },
        {
          number: 1,
          label: "Watershed Hub",
          liveConnected: true,
          liveTitle: "Artifacts M1 Watershed Hub",
          liveAuthor: "Gideon",
          commentCount: 2,
        },
      ]),
    ];
  },
);

export const liveGithubStoreAndVerdicts = test(
  "reactively classifies Astra verdicts, Cubic sign-off, and CI from cf-github-store",
  (t) => {
    const owner = t.owner("Gideon");
    const store = GithubStoreFixture({});
    const app = M1Tracker({ githubStore: store });
    return [
      owner.sees(app.githubStoreLive, false),
      owner.sees(app.readyToMergeCount, 0),
      owner.sends(store.publish, {
        rows: [
          {
            author: "mathpirate",
            baseRef: "main",
            checkRollup: "success",
            checkTotal: 4,
            cubicLastReviewAt: "2026-12-20T18:00:00Z",
            cubicSignedOff: true,
            cubicThreadsUnknown: false,
            cubicUnresolvedThreads: 0,
            draft: false,
            failedChecks: [],
            headCommittedAt: "2026-12-20T17:00:00Z",
            headRef: "neon/row-s1-port",
            headSha: "abc1234",
            htmlUrl: "https://github.com/commonfabric/cfs/pull/13500",
            key: "pr-13500",
            merged: false,
            mergedAt: "",
            number: 13500,
            pendingCheckCount: 0,
            repo: "commonfabric/cfs",
            requestedReviewers: [],
            reviews: [
              {
                // Opening line approves even though body mentions earlier hold.
                bodyExcerpt:
                  "Review by Astra: I support merging abc1234 now that CI is green.\nPrevious hold on P2 is resolved.",
                isBot: false,
                login: "mathpirate",
                state: "COMMENTED",
                submittedAt: "2026-12-20T18:10:00Z",
              },
            ],
            state: "open",
            title: "Port Story 1 to Compiled Row Runtime v2",
            unresolvedThreads: 0,
            updatedAt: "2026-12-20T18:15:00Z",
          },
          {
            author: "mathpirate",
            baseRef: "main",
            checkRollup: "failure",
            checkTotal: 4,
            cubicLastReviewAt: "2026-12-20T17:30:00Z",
            cubicSignedOff: false,
            cubicThreadsUnknown: false,
            cubicUnresolvedThreads: 2,
            draft: false,
            failedChecks: ["python-tests"],
            headCommittedAt: "2026-12-20T17:00:00Z",
            headRef: "neon/row-s2-port",
            headSha: "def5678",
            htmlUrl: "https://github.com/commonfabric/cfs/pull/13501",
            key: "pr-13501",
            merged: false,
            mergedAt: "",
            number: 13501,
            pendingCheckCount: 0,
            repo: "commonfabric/cfs",
            requestedReviewers: [],
            reviews: [
              {
                bodyExcerpt:
                  "Review by Astra: I would hold def5678 for one P2 finding.",
                isBot: false,
                login: "mathpirate",
                state: "COMMENTED",
                submittedAt: "2026-12-20T17:45:00Z",
              },
            ],
            state: "open",
            title: "Port Story 2 to Compiled Row Runtime v2",
            unresolvedThreads: 2,
            updatedAt: "2026-12-20T17:50:00Z",
          },
        ],
      }),
      owner.sees(app.githubStoreLive, true),
      owner.sees(app.readyToMergeCount, 1),
      owner.sees(app.pullRequests, [
        {
          key: "commonfabric/cfs#13500",
          track: "s1",
          astra: { verdict: "supports" },
          cubic: { signedOff: true, unresolvedThreads: 0 },
        },
        {
          key: "commonfabric/cfs#13501",
          track: "s2",
          astra: { verdict: "holds" },
          cubic: { signedOff: false, unresolvedThreads: 2 },
        },
      ]),
    ];
  },
);

export const decisionsWatchlistAndSnapshot = test(
  "manages watched PRs, snapshot sync, topic questions, and decisions",
  (t) => {
    const owner = t.owner("Gideon");
    const app = M1Tracker({});
    return [
      owner.sends(app.seedM1Defaults, undefined),
      owner.sends(app.addWatchedPr, {
        pr: "labs#10704",
        track: "overlap",
        reason: "Shell directory session sharing",
      }),
      owner.sees(app.watchedPrs, [
        { key: "commonfabric/cfs#12852" },
        { key: "commonfabric/labs#10704" },
      ]),
      owner.sends(app.removeWatchedPr, { key: "commonfabric/labs#10704" }),
      owner.sees(app.watchedPrs, [{ key: "commonfabric/cfs#12852" }]),
      owner.sends(app.addDecision, {
        title: "Cut over M1 tracker to Watershed",
        track: "overlap",
        recommendation:
          "Deploy compiled-row m1-tracker and bind Watershed Topics.",
      }),
      owner.sees(app.openDecisionCount, 5),
      owner.sends(app.updateDecision, {
        decisionId: "dec-tm-numbering",
        status: "decided",
        decisionNote: "Approved sequential merge-time TM assignment.",
      }),
      owner.sees(app.openDecisionCount, 4),
      owner.sends(app.toggleTopicQuestion, { id: "tq-r3-shared-artifact" }),
      owner.sees(app.topicQuestions, [
        { id: "tq-r3-shared-artifact", status: "resolved" },
        { id: "tq-oa2b-keeper", status: "open" },
        { id: "tq-watershed-cutover", status: "open" },
      ]),
    ];
  },
);

export const snapshotSyncAndAllViewsRender = test(
  "publishes GitHub PR snapshots, persists annotations, and renders all four views",
  (t) => {
    const owner = t.owner("Gideon");
    const app = M1Tracker({});
    return [
      owner.presses(button("Load M1 catalog", app)),
      owner.sees(app.seeded, true),
      owner.sends(app.publishGitHubSnapshot, {
        generatedAt: "2026-12-21T08:00:00Z",
        source: "sync-m1-v2",
        pullRequests: [
          {
            key: "commonfabric/cfs#13510",
            repo: "commonfabric/cfs",
            number: 13510,
            title: "Project GitHub PR details to Compiled Row v2",
            url: "https://github.com/commonfabric/cfs/pull/13510",
            author: "mathpirate",
            headRefName: "neon/row-github-store",
            baseRefName: "row-runtime",
            state: "open",
            isDraft: false,
            createdAt: "2026-12-21T07:00:00Z",
            updatedAt: "2026-12-21T07:55:00Z",
            track: "s3",
            checkRollup: "success",
            checkTotal: 5,
            failedChecks: [],
            pendingCheckCount: 0,
            cubicSignedOff: true,
            cubicUnresolvedThreads: 0,
            astraVerdict: "supports",
            astraSummary: "I support merging 980ab52e57 now that CI is green.",
          },
        ],
      }),
      owner.sees(app.readyToMergeCount, 1),
      owner.sends(app.annotatePr, {
        key: "commonfabric/cfs#13510",
        priority: "high",
        note: "Ready for Gideon review on wake-up.",
      }),
      owner.presses(button("PR Pipeline", app)),
      owner.sees(app.activeView, "prs"),
      owner.presses(button("Topics Pulse", app)),
      owner.sees(app.activeView, "topics"),
      owner.presses(button("Decision Queue", app)),
      owner.sees(app.activeView, "decisions"),
      owner.presses(button("Milestone Readiness", app)),
      owner.sees(app.activeView, "matrix"),
    ];
  },
);
