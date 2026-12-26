/** Native Compiled Row Runtime v2 tests for the Artifacts M1 Project Tracker. */

import { button, field, test } from "@commonfabric/pattern-language/test";
import { GithubStoreFixture } from "./github-store.fixture.ts";
import { M1Tracker } from "./main.tsx";
import { TopicsBoardFixture } from "./topics-board.fixture.ts";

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
      }).refused("role"),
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
      // Latest run card stays on top while earlier runs expand/collapse per session (owner + reader).
      owner.sees(app.expandedScorecardTrack, ""),
      owner.sends(app.toggleScorecardHistory, { track: "s1" }),
      owner.sees(app.expandedScorecardTrack, "s1"),
      owner.sends(app.toggleScorecardHistory, { track: "s1" }),
      owner.sees(app.expandedScorecardTrack, ""),
      reader.sends(app.toggleScorecardHistory, { track: "s1" }),
      reader.sees(app.expandedScorecardTrack, "s1"),
      owner.sees(app.expandedScorecardTrack, ""),
      owner.sees(app.activity, [
        { body: "Loaded canonical M1 milestone catalog" },
        { body: "Updated milestone step s1-08 to passing-live" },
        { body: "Recorded S1 scorecard: Watershed Run 1 (15 pass / 0 fail)" },
      ]),
    ];
  },
);

export const liveTopicsBoardComposition = test(
  "rolls up live Topics board rows vs snapshot fallback without falsifying liveConnected",
  (t) => {
    const owner = t.owner("Gideon");
    const board = TopicsBoardFixture({});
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
      owner.sends(board.recordComment, { number: 1 }),
      owner.sends(app.addTopic, {
        number: 1,
        label: "Watershed Hub",
        role: "Live topic #1",
      }),
      // Live cross-space InstanceRef tracks Watershed Topics board revision & rows.
      owner.sees(app.topicsLive, true),
      owner.sees(app.topicsBoardRevision, 2),
      // Sync a snapshot for top/4271 (not on the fixture board) and top/1.
      owner.sends(app.publishTopicsSnapshot, {
        revision: 2,
        topics: [
          {
            number: 4271,
            title: "Snapshot Hub Title",
            author: "Team",
            commentCount: 5,
            lastActivityMs: 1_766_200_000_000,
            bodySnippet: "Synced from Watershed Topics.",
          },
        ],
      }),
      owner.sees(app.topicsSnapshotRevision, 2),
      // Older revision is ignored and does not regress snapshotRevision or rows.
      owner.sends(app.publishTopicsSnapshot, {
        revision: 1,
        topics: [],
      }),
      owner.sees(app.topicsSnapshotRevision, 2),
      // top/4271 uses snapshot fallback (liveConnected: false, snapshotAvailable: true);
      // top/1 comes from live board rows (liveConnected: true).
      owner.sees(app.topicRollups, [
        {
          number: 4271,
          liveConnected: false,
          snapshotAvailable: true,
          liveTitle: "Snapshot Hub Title",
          commentCount: 5,
        },
        { number: 4554, liveConnected: false, snapshotAvailable: false },
        { number: 4480, liveConnected: false, snapshotAvailable: false },
        { number: 4616, liveConnected: false, snapshotAvailable: false },
        {
          number: 1,
          label: "Watershed Hub",
          liveConnected: true,
          snapshotAvailable: false,
          liveTitle: "Artifacts M1 Watershed Hub",
          liveAuthor: "Gideon",
          commentCount: 1,
        },
      ]),
    ];
  },
);

export const liveGithubStorePrivacyAndClear = test(
  "enforces cf-github-store PerUser privacy, clear-to-empty, and unavailable fallback",
  (t) => {
    const owner = t.owner("Gideon");
    const reader = t.reader("Teammate");
    const store = GithubStoreFixture({});
    const app = M1Tracker({ githubStore: store });
    return [
      owner.sees(app.githubStoreLive, false),
      reader.sees(app.githubStoreLive, false),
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
                commitId: "abc1234",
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
                commitId: "def5678",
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
      // Owner sees both private PRs; reader sees zero private rows.
      owner.sees(app.githubStoreLive, true),
      owner.sees(app.readyToMergeCount, 1),
      owner.sees(app.pullRequests, [
        {
          key: "commonfabric/cfs#13500",
          track: "s1",
          astra: { verdict: "supports", stale: false },
          cubic: {
            signedOff: true,
            unresolvedThreads: 0,
            threadsUnknown: false,
          },
        },
        {
          key: "commonfabric/cfs#13501",
          track: "s2",
          astra: { verdict: "holds", stale: false },
          cubic: {
            signedOff: false,
            unresolvedThreads: 2,
            threadsUnknown: false,
          },
        },
      ]),
      reader.sees(app.githubStoreLive, false),
      reader.sees(app.pullRequests, []),
      // Publishing empty rows over a 2-PR store clears both store and tracker.
      owner.sends(store.publish, { rows: [] }),
      owner.sees(store.pullRequestItems, []),
      owner.sees(app.pullRequests, []),
      owner.sees(app.readyToMergeCount, 0),
      // Withdrawing availability transitions githubStoreLive back to false.
      owner.sends(store.unavailable, undefined),
      owner.sees(app.githubStoreLive, false),
    ];
  },
);

export const decisionsWatchlistAndSnapshotOrdering = test(
  "preserves watched PR track on update, rejects older snapshots, and manages decisions",
  (t) => {
    const owner = t.owner("Gideon");
    const app = M1Tracker({});
    return [
      owner.sends(app.seedM1Defaults, undefined),
      owner.sends(app.addWatchedPr, {
        pr: "labs#10704",
        track: "s2",
        reason: "Shell directory session sharing",
      }),
      // Passing empty `track` preserves the existing "s2" track instead of resetting to "overlap".
      owner.sends(app.addWatchedPr, {
        pr: "HTTPS://GITHUB.COM/commonfabric/labs/pull/10704",
        track: "",
        reason: "Updated reason",
      }),
      owner.sees(app.watchedPrs, [
        { key: "commonfabric/cfs#12852", track: "overlap" },
        {
          key: "commonfabric/labs#10704",
          track: "s2",
          reason: "Updated reason",
        },
      ]),
      owner.sends(app.removeWatchedPr, { key: "commonfabric/labs#10704" }),
      owner.sees(app.watchedPrs, [{ key: "commonfabric/cfs#12852" }]),
      // Newer snapshot is accepted; older snapshot timestamp is rejected without wiping.
      owner.sends(app.publishGitHubSnapshot, {
        generatedAt: "2026-12-21T10:00:00Z",
        source: "sync-m1",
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
            headSha: "980ab52e57",
            headCommittedAt: "2026-12-21T07:50:00Z",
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
            cubicThreadsUnknown: false,
            astraVerdict: "supports",
            astraSummary: "I support merging 980ab52e57 now that CI is green.",
            astraUpdatedAt: "2026-12-21T08:00:00Z",
            astraCommitId: "980ab52e57",
          },
        ],
      }),
      owner.sees(app.readyToMergeCount, 1),
      owner.sends(app.publishGitHubSnapshot, {
        generatedAt: "2026-12-21T09:00:00Z",
        source: "delayed-sync",
        pullRequests: [],
      }),
      owner.sees(app.readyToMergeCount, 1),
      owner.sends(app.addDecision, {
        title: "Cut over M1 tracker to Watershed",
        track: "overlap",
        context: "",
        recommendation:
          "Deploy compiled-row m1-tracker and bind Watershed Topics.",
        relatedRef: "",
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
            headSha: "980ab52e57",
            headCommittedAt: "2026-12-21T07:50:00Z",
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
            cubicThreadsUnknown: false,
            astraVerdict: "supports",
            astraSummary: "I support merging 980ab52e57 now that CI is green.",
            astraUpdatedAt: "2026-12-21T08:00:00Z",
            astraCommitId: "980ab52e57",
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
      // toggleEditor populates the PerSession draft fields and clears them on id="".
      owner.sends(app.toggleEditor, {
        id: "commonfabric/cfs#13510",
        status: "high",
        note: "Ready for Gideon review on wake-up.",
      }),
      owner.sees(field("Status or priority", app).value, "high"),
      owner.sees(
        field("Item note", app).value,
        "Ready for Gideon review on wake-up.",
      ),
      owner.presses(button("Save PR note", app)),
      owner.presses(button("Close editor", app)),
      owner.sees(field("Status or priority", app).value, ""),
      owner.sees(field("Item note", app).value, ""),
      owner.presses(button("Topics Pulse", app)),
      owner.sees(app.activeView, "topics"),
      owner.presses(button("Decision Queue", app)),
      owner.sees(app.activeView, "decisions"),
      owner.presses(button("Milestone Readiness", app)),
      owner.sees(app.activeView, "matrix"),
    ];
  },
);

export const browserCreationControlsAndSameTabGuard = test(
  "exposes owner/writer creation controls in browser UI, preserves draft on active-tab click, and blocks readers",
  (t) => {
    const owner = t.owner("Gideon");
    const reader = t.reader("Teammate");
    const app = M1Tracker({});
    return [
      // 1. PR tab: owner adds watched PR via browser form controls; clicking active tab preserves draft.
      owner.presses(button("PR Pipeline", app)),
      owner.sees(app.activeView, "prs"),
      owner.fills(field("Item ID or title", app), "commonfabric/cfs#13504"),
      owner.fills(field("Status or priority", app), "Row GitHub store"),
      owner.presses(button("PR Pipeline", app)),
      owner.presses(button("Add watched PR", app)),
      owner.sees(app.watchedPrs, [{
        key: "commonfabric/cfs#13504",
        reason: "Row GitHub store",
      }]),
      // 2. Topics tab: owner tracks a topic and pins a question.
      owner.presses(button("Topics Pulse", app)),
      owner.sees(app.activeView, "topics"),
      owner.fills(field("Item ID or title", app), "4800"),
      owner.fills(field("Status or priority", app), "Row Runtime Dogfooding"),
      owner.fills(field("Item note", app), "Tracker cutover notes"),
      owner.presses(button("Add tracked topic", app)),
      owner.sees(app.trackedTopics, [{
        number: 4800,
        label: "Row Runtime Dogfooding",
      }]),
      owner.sees(field("Item ID or title", app).value, ""),
      owner.sees(field("Status or priority", app).value, ""),
      owner.sees(field("Item note", app).value, ""),
      owner.fills(field("Item ID or title", app), "4800"),
      owner.fills(field("Status or priority", app), "Budget headroom OK?"),
      owner.fills(field("Item note", app), "Verify with cf-github-store"),
      owner.presses(button("Pin topic question", app)),
      owner.sees(field("Item ID or title", app).value, ""),
      owner.sees(field("Status or priority", app).value, ""),
      owner.sees(field("Item note", app).value, ""),
      owner.presses(button("Pin topic question", app)),
      owner.sees(app.topicQuestions, [{
        topicNumber: 4800,
        question: "Budget headroom OK?",
      }]),
      // 3. Decisions tab: owner adds a decision via browser controls.
      owner.presses(button("Decision Queue", app)),
      owner.sees(app.activeView, "decisions"),
      owner.fills(field("Item ID or title", app), "Ship M1 Tracker v2"),
      owner.fills(field("Status or priority", app), "Ready for Watershed"),
      owner.fills(field("Item note", app), "Upgrade root deploy"),
      owner.presses(button("Add decision", app)),
      owner.sees(field("Item ID or title", app).value, ""),
      owner.sees(field("Status or priority", app).value, ""),
      owner.sees(field("Item note", app).value, ""),
      owner.presses(button("Add decision", app)),
      owner.sees(app.openDecisionCount, 1),
      owner.sees(app.decisions, [{ title: "Ship M1 Tracker v2" }]),
      // 4. Reader cannot mutate via any of the creation verbs.
      reader.sends(app.addWatchedPr, {
        pr: "commonfabric/cfs#99999",
        track: "",
        reason: "",
      }).refused("role"),
      reader.sends(app.addTopic, { number: 9999, label: "No", role: "No" })
        .refused("role"),
      reader.sends(app.addTopicQuestion, {
        topicNumber: 4800,
        question: "No",
        note: "",
      }).refused("role"),
      reader.sends(app.addDecision, {
        title: "Unauthorized",
        track: "",
        context: "",
        recommendation: "",
        relatedRef: "",
      }).refused("role"),
    ];
  },
);
