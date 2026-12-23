import { control, test } from "@commonfabric/pattern-language/test";
import { GithubStoreFixture } from "./github-store.fixture.ts";
import { PrPipelineHarness } from "./pr-pipeline.harness.tsx";

export const prPipelineViewLiveOverrideAndReaderFallback = test(
  "PrPipelineView suppresses stale ready status on overlapping live PRs while keeping reader snapshot fallback",
  (t) => {
    const owner = t.owner("Gideon");
    const reader = t.reader("Teammate");
    const store = GithubStoreFixture({});
    const view = PrPipelineHarness({
      githubStore: store,
      snapshotPrs: [
        {
          key: "commonfabric/cfs#960",
          repo: "commonfabric/cfs",
          number: 960,
          title: "Green snapshot vs newer failing live head",
          url: "https://github.com/commonfabric/cfs/pull/960",
          author: "mathpirate",
          headRefName: "neon/m1-s1-r3-960",
          baseRefName: "main",
          headSha: "aaa1111000000000000000000000000000000001",
          headCommittedAt: "2026-12-22T00:00:00Z",
          state: "open",
          isDraft: false,
          createdAt: "2026-12-22T00:00:00Z",
          updatedAt: "2026-12-22T00:05:00Z",
          mergedAt: "",
          track: "s1",
          mergeable: "MERGEABLE",
          reviewDecision: "APPROVED",
          checkRollup: "success",
          checkTotal: 4,
          failedChecks: [],
          pendingCheckCount: 0,
          cubicSignedOff: true,
          cubicUnresolvedThreads: 0,
          cubicThreadsUnknown: false,
          cubicLastReviewAt: "2026-12-22T00:04:00Z",
          astraVerdict: "supports",
          astraSummary: "I support merging aaa1111.",
          astraUpdatedAt: "2026-12-22T00:05:00Z",
          astraUrl: "https://github.com/commonfabric/cfs/pull/960#r1",
          astraCommitId: "aaa1111000000000000000000000000000000001",
        },
        {
          key: "commonfabric/cfs#961",
          repo: "commonfabric/cfs",
          number: 961,
          title: "Snapshot-only ready PR",
          url: "https://github.com/commonfabric/cfs/pull/961",
          author: "mathpirate",
          headRefName: "neon/m1-s1-r3-961",
          baseRefName: "main",
          headSha: "bbb2222000000000000000000000000000000001",
          headCommittedAt: "2026-12-22T00:00:00Z",
          state: "open",
          isDraft: false,
          createdAt: "2026-12-22T00:00:00Z",
          updatedAt: "2026-12-22T00:05:00Z",
          mergedAt: "",
          track: "s1",
          mergeable: "MERGEABLE",
          reviewDecision: "APPROVED",
          checkRollup: "success",
          checkTotal: 4,
          failedChecks: [],
          pendingCheckCount: 0,
          cubicSignedOff: true,
          cubicUnresolvedThreads: 0,
          cubicThreadsUnknown: false,
          cubicLastReviewAt: "2026-12-22T00:04:00Z",
          astraVerdict: "supports",
          astraSummary: "I support merging bbb2222.",
          astraUpdatedAt: "2026-12-22T00:05:00Z",
          astraUrl: "https://github.com/commonfabric/cfs/pull/961#r1",
          astraCommitId: "bbb2222000000000000000000000000000000001",
        },
      ],
    });
    return [
      // Publish newer failing live head for #960 into the owner's PerUser store.
      owner.sends(store.publish, {
        rows: [
          {
            author: "mathpirate",
            baseRef: "main",
            checkRollup: "failure",
            checkTotal: 4,
            cubicLastReviewAt: "2026-12-22T00:04:00Z",
            cubicSignedOff: true,
            cubicThreadsUnknown: false,
            cubicUnresolvedThreads: 0,
            draft: false,
            failedChecks: ["ci/tests"],
            headCommittedAt: "2026-12-22T00:10:00Z",
            headRef: "neon/m1-s1-r3-960",
            headSha: "aaa1111000000000000000000000000000000002",
            htmlUrl: "https://github.com/commonfabric/cfs/pull/960",
            key: "pr-960",
            merged: false,
            mergedAt: "",
            number: 960,
            pendingCheckCount: 0,
            repo: "commonfabric/cfs",
            requestedReviewers: [],
            reviews: [],
            state: "open",
            title: "Green snapshot vs newer failing live head",
            unresolvedThreads: 0,
            updatedAt: "2026-12-22T00:10:00Z",
          },
        ],
      }),
      // Owner with live failing #960 sees live override (NOT stale "ready") on #960,
      // while non-overlapping #961 retains its snapshot status.
      owner.sees(
        control("status", "Status for commonfabric/cfs#960", view).textContent,
        "live (see Live cf-github-store PRs above)",
      ),
      owner.sees(
        control("status", "Status for commonfabric/cfs#961", view).textContent,
        "ready · CI: success · Astra: supports · Cubic: 0 unresolved · signed off",
      ),
      // Reader without PerUser live store access retains snapshot-only fallback on #960.
      reader.sees(
        control("status", "Status for commonfabric/cfs#960", view).textContent,
        "ready · CI: success · Astra: supports · Cubic: 0 unresolved · signed off",
      ),
    ];
  },
);
